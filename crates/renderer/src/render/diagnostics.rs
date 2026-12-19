//! Diagnostic-only schedule boundaries; normal artifacts contain no hooks.
//!
//! Ordering constraints are not adjacency guarantees. Slot 26 brackets the
//! public renderer system, including any other work scheduled between its
//! probes: the private pipeline-cache system is not ordered relative to the
//! begin probe and may be included. Slot 27 brackets the entire Render set, including pipeline-cache
//! processing. Their difference is not a pure pipeline-cache measurement.
//! First/Last markers bracket the intervening main schedules; other work in
//! First or Last may execute outside those markers.
#![cfg(feature = "diagnostics")]

use crate::diagnostics;
use bevy::{
    prelude::*,
    render::{renderer::render_system, Render, RenderApp, RenderSystems},
};

#[derive(Resource, Default)]
struct MainSpan(Option<diagnostics::Span>);

#[derive(Resource, Default)]
struct RenderSpans {
    renderer: Option<diagnostics::Span>,
    render_set: Option<diagnostics::Span>,
}

fn begin_main(mut state: ResMut<MainSpan>) {
    assert!(state.0.is_none(), "Main diagnostic span already open");
    state.0 = Some(diagnostics::span(28));
}

fn end_main(mut state: ResMut<MainSpan>) {
    drop(state.0.take());
}

fn begin_render_set(mut state: ResMut<RenderSpans>) {
    assert!(
        state.render_set.is_none(),
        "Render-set diagnostic span already open"
    );
    state.render_set = Some(diagnostics::span(27));
}

fn end_render_set(mut state: ResMut<RenderSpans>) {
    drop(state.render_set.take());
}

fn begin_renderer(mut state: ResMut<RenderSpans>) {
    assert!(
        state.renderer.is_none(),
        "Renderer diagnostic span already open"
    );
    state.renderer = Some(diagnostics::span(26));
}

fn end_renderer(mut state: ResMut<RenderSpans>) {
    drop(state.renderer.take());
}

/// Install once after plugin finish/cleanup. Each App/RenderApp retains its own
/// optional guards; successful boundaries and resource teardown close via Drop.
pub fn install(app: &mut App) {
    tracing::subscriber::set_global_default(RenderSubscriber)
        .expect("Isolated renderer diagnostics subscriber");
    assert!(
        !app.world().contains_resource::<MainSpan>(),
        "Render diagnostics already installed"
    );
    app.init_resource::<MainSpan>();
    app.add_systems(First, begin_main);
    app.add_systems(Last, end_main);

    let render = app.sub_app_mut(RenderApp);
    render.world_mut().init_resource::<RenderSpans>();
    render.add_systems(
        Render,
        (
            begin_render_set
                .after(RenderSystems::Prepare)
                .before(RenderSystems::Render),
            begin_renderer
                .in_set(RenderSystems::Render)
                .before(render_system),
            end_renderer
                .in_set(RenderSystems::Render)
                .after(render_system),
            end_render_set
                .after(RenderSystems::Render)
                .before(RenderSystems::Cleanup),
        ),
    );
}

// Public trace spans from the pinned Bevy renderer. They are enabled only in
// diagnostic artifacts; no dependency source is patched. These measure CPU
// calls, not GPU completion. Graph spans may nest and cannot be added together.
struct RenderSubscriber;
fn trace_slot(metadata: &tracing::Metadata<'_>) -> Option<usize> {
    if !metadata.target().starts_with("bevy_render::renderer") {
        return None;
    }
    match metadata.name() {
        "run_graph" => Some(29),
        "command_buffer_generation_tasks" => Some(30),
        "submit_graph_commands" => Some(31),
        "present_frames" => Some(32),
        _ => None,
    }
}
thread_local! {static TRACE_STACK:std::cell::RefCell<[Vec<Option<bevy::platform::time::Instant>>;4]>=const{std::cell::RefCell::new([const{Vec::new()};4])};}
impl tracing::Subscriber for RenderSubscriber {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        trace_slot(metadata).is_some()
    }
    fn new_span(&self, attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(trace_slot(attrs.metadata()).unwrap() as u64 + 1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, _: &tracing::Event<'_>) {}
    fn enter(&self, id: &tracing::span::Id) {
        TRACE_STACK.with(|stack| {
            stack.borrow_mut()[id.into_u64() as usize - 30].push(diagnostics::start())
        });
    }
    fn exit(&self, id: &tracing::span::Id) {
        let slot = id.into_u64() as usize - 1;
        let start = TRACE_STACK.with(|stack| {
            stack.borrow_mut()[slot - 29]
                .pop()
                .expect("Render trace stack")
        });
        diagnostics::end(slot, start);
    }
}

#[cfg(test)]
mod trace_tests {
    use super::*;
    #[test]
    fn public_renderer_spans_keep_nested_counts_and_ignore_other_targets() {
        diagnostics::enable(true);
        tracing::subscriber::with_default(RenderSubscriber, || {
            let outer =
                tracing::info_span!(target:"bevy_render::renderer::graph_runner","run_graph");
            let _outer = outer.enter();
            {
                let inner =
                    tracing::info_span!(target:"bevy_render::renderer::graph_runner","run_graph");
                let _inner = inner.enter();
            }
            {
                let submit = tracing::info_span!(target:"bevy_render::renderer::graph_runner","submit_graph_commands");
                let _submit = submit.enter();
            }
            {
                let ignored = tracing::info_span!(target:"other","submit_graph_commands");
                let _ignored = ignored.enter();
            }
        });
        let values = diagnostics::read();
        assert_eq!(values[29 * 2 + 1], 2.);
        assert_eq!(values[31 * 2 + 1], 1.);
        assert!(values[29 * 2] >= values[31 * 2]);
        diagnostics::enable(false);
    }
}
