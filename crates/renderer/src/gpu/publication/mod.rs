//! Main-World producer edges and Render-World receipts for actual map consumers.
//! No component payloads are mirrored into this queue.
pub mod journal;
use crate::native_scene_graph::{AcceptedView, Evidence};
use crate::world_scene::{rendered_view, ExtractedViews};
use bevy::{
    app::AppLabel,
    prelude::*,
    render::{
        sync_world::{MainEntity, RenderEntity},
        RenderApp,
    },
};
pub use journal::{ConsumerCursor, DomainCursor, Domains, OutputShape, Publication, Token};

#[derive(Resource, Default)]
pub struct Queue {
    journal: journal::Journal<Entity>,
    baseline_entity: Option<Entity>,
    baseline: Option<journal::DomainBaseline>,
}
impl Queue {
    pub(crate) fn mark(&mut self, entity: Entity, domains: Domains) {
        self.journal.mark_domains(entity, domains);
    }
    pub fn pending_publication(&self, entity: Entity) -> Option<Publication> {
        self.journal.pending_publication(&entity)
    }
    pub(crate) fn capture_baseline(&mut self, entity: Entity) {
        self.baseline = Some(self.journal.baseline(&entity));
        self.baseline_entity = Some(entity);
    }
    pub(crate) fn retain_unchanged(&mut self, entity: Entity, unchanged: Domains) {
        if self.baseline_entity != Some(entity) {
            return;
        }
        let Some(baseline) = self.baseline else {
            return;
        };
        self.journal.retain_unchanged(&entity, baseline, unchanged);
    }
}
pub fn mark(world: &mut World, entity: Entity) {
    mark_domains(world, entity, Domains::ALL);
}
pub fn mark_domains(world: &mut World, entity: Entity, domains: Domains) {
    // Cold CPU owners may exist before RenderApp takes the very same World.
    world.init_resource::<Queue>();
    world.resource_mut::<Queue>().mark(entity, domains);
}
/// Snapshot domain versions before this view frame's first producer edge.
/// A later successful seal rewinds only unchanged geometry/palette/texture.
pub fn capture_frame_baseline(world: &mut World, entity: Entity) {
    world.init_resource::<Queue>();
    world.resource_mut::<Queue>().capture_baseline(entity);
}
pub fn remove(world: &mut World, entity: Entity) {
    if let Some(mut queue) = world.get_resource_mut::<Queue>() {
        queue.journal.remove(&entity);
    }
}
pub fn stats(world: &World) -> serde_json::Value {
    let [notifications, pending, acknowledged, stale] = world
        .get_resource::<Queue>()
        .map_or([0; 4], |queue| queue.journal.stats());
    serde_json::json!({"producerNotifications":notifications,"pendingEntities":pending,"acknowledgedNotifications":acknowledged,"staleAcknowledgements":stale,
        "trackedProducerEntities":world.get_resource::<Queue>().map_or(0,|queue|queue.journal.tracked_producers()),
        "publicationDomains":["transform","geometry","palette","material","texture","order"],
        "scope":"Producer edges, not byte differences or GPU completion; exact publication and generation receipts acknowledge only successful frames."})
}
/// Finalize only after the host has checked submission and presentation, or
/// after a successful offscreen submission. The accepted encoding is consumed
/// once, and its view/token decisions feed both the journal and diagnostics.
pub fn accept_frame(app: &mut App) -> bool {
    let apps = app.sub_apps_mut();
    let main = apps.main.world_mut();
    let render = apps
        .sub_apps
        .get_mut(&RenderApp.intern())
        .unwrap()
        .world_mut();
    let generation = render.resource::<crate::DrawState>().gpu_generation;
    let accepted = render.resource_scope(|render, evidence: Mut<Evidence>| {
        evidence.accept(generation, |drawn| {
            let mut views = Vec::with_capacity(drawn.len());
            for &view in drawn {
                let Some(row) = render
                    .resource::<ExtractedViews>()
                    .prepared(generation)
                    .and_then(|prepared| rendered_view(prepared, view))
                else {
                    continue;
                };
                let current = main.get::<crate::world_scene::ViewPacket>(row.main);
                if main.resource::<crate::views::Handles>().models.get(&view) != Some(&row.main)
                    || main.get::<RenderEntity>(row.main).map(RenderEntity::id) != Some(row.render)
                    || render.get::<MainEntity>(row.render).map(MainEntity::id) != Some(row.main)
                    || current.is_none_or(|packet| {
                        packet.revision != row.token.revision
                            || packet.resource_generation != row.token.resource_generation
                    })
                {
                    continue;
                }
                let Some(mut gpu) = render.get_mut::<crate::world_gpu::GpuWorld>(row.render) else {
                    continue;
                };
                if gpu.prepared_token(generation) != Some(row.token) {
                    continue;
                }
                if (row.publication.is_some() || gpu.needs_submission())
                    && gpu.prepared_domains_match(generation, row.token, row.publication)
                    && gpu.acknowledge(generation, row.token)
                {
                    if let (Some(publication), Some(mut queue)) =
                        (row.publication, main.get_resource_mut::<Queue>())
                    {
                        queue.journal.acknowledge_publication(
                            &row.main,
                            publication,
                            publication.domains,
                        );
                    }
                }

                // A resident view that was redrawn may already have accepted
                // this exact token on a previous frame and have no new ticket.
                if !gpu.needs_submission() {
                    views.push(AcceptedView {
                        view,
                        token: row.token,
                    });
                }
            }
            views
        })
    });
    render.resource_mut::<ExtractedViews>().clear_prepared();
    accepted
}

#[cfg(test)]
mod recovery_receipt_tests {
    use super::*;
    use bevy::app::SubApp;

    /// Exercise the real production receipt consumer with its graphics owners
    /// absent, as during lost/rejected replacement. This does not synthesize a
    /// prepared GpuWorld or claim a successful GPU draw/recovery.
    fn retired_app(generation: u64) -> (App, Entity, Token, Publication) {
        let mut app = App::new();
        let token = Token {
            revision: 19,
            resource_generation: 5,
        };
        let entity = app
            .world_mut()
            .spawn(crate::world_scene::ViewPacket {
                revision: token.revision,
                resource_generation: token.resource_generation,
                ..Default::default()
            })
            .id();
        mark_domains(
            app.world_mut(),
            entity,
            Domains::GEOMETRY | Domains::TEXTURE,
        );
        let publication = app
            .world()
            .resource::<Queue>()
            .pending_publication(entity)
            .unwrap();
        app.init_resource::<crate::views::Handles>();
        app.world_mut()
            .resource_mut::<crate::views::Handles>()
            .models
            .insert(7, entity);
        let mut render = SubApp::new();
        let mut state = crate::draw_state([800, 600]);
        state.gpu_generation = generation;
        state.frames.store(43, std::sync::atomic::Ordering::Relaxed);
        render.insert_resource(state);
        render.init_resource::<ExtractedViews>();
        let render_entity = render.world_mut().spawn(MainEntity::from(entity)).id();
        app.world_mut()
            .entity_mut(entity)
            .insert(RenderEntity::from(render_entity));
        render.init_resource::<crate::native_scene_graph::Evidence>();
        app.insert_sub_app(RenderApp, render);
        (app, entity, token, publication)
    }

    fn inject(
        app: &mut App,
        entity: Entity,
        publication: Publication,
        token: Token,
        generation: u64,
    ) {
        let render_entity = app.world().get::<RenderEntity>(entity).unwrap().id();
        app.sub_app_mut(RenderApp)
            .world_mut()
            .resource_mut::<ExtractedViews>()
            .inject_prepared_for_test(
                generation,
                crate::world_scene::PreparedView {
                    view: 7,
                    main: entity,
                    render: render_entity,
                    token,
                    publication: Some(publication),
                },
            );
    }

    fn assert_pending(app: &App, entity: Entity, publication: Publication) {
        assert_eq!(
            app.world().resource::<Queue>().pending_publication(entity),
            Some(publication)
        );
        assert_eq!(stats(app.world())["acknowledgedNotifications"], 0);
        let render = app.sub_app(RenderApp).world();
        assert!(render.resource::<ExtractedViews>().prepared(8).is_none());
        assert_eq!(
            render
                .resource::<crate::DrawState>()
                .frames
                .load(std::sync::atomic::Ordering::Relaxed),
            43
        );
        assert!(render
            .resource::<crate::native_scene_graph::Evidence>()
            .snapshot(serde_json::json!({}))["frameReceipt"]
            .is_null());
    }

    fn encode_view(app: &App, generation: u64) {
        let evidence = app.sub_app(RenderApp).world().resource::<Evidence>();
        evidence.begin(generation);
        evidence.encoded(
            generation,
            crate::native_scene_graph::EncodedPasses {
                views: [7].into(),
                ..Default::default()
            },
        );
    }

    #[test]
    fn retired_generation_cannot_ack_the_retained_or_a_newer_publication() {
        let (mut app, entity, token, publication) = retired_app(8);
        inject(&mut app, entity, publication, token, 7);
        encode_view(&app, 7);
        assert!(!accept_frame(&mut app));
        assert_pending(&app, entity, publication);

        // A real producer may change while recovery is waiting. The same old
        // receipt still cannot consume the newer ticket in the same journal.
        mark_domains(app.world_mut(), entity, Domains::TRANSFORM);
        app.world_mut()
            .get_mut::<crate::world_scene::ViewPacket>(entity)
            .unwrap()
            .revision += 1;
        let newer = app
            .world()
            .resource::<Queue>()
            .pending_publication(entity)
            .unwrap();
        assert_ne!(newer.serial, publication.serial);
        inject(&mut app, entity, publication, token, 7);
        encode_view(&app, 7);
        assert!(!accept_frame(&mut app));
        assert_pending(&app, entity, newer);
        assert_eq!(
            app.sub_app(RenderApp)
                .world()
                .resource::<crate::DrawState>()
                .gpu_generation,
            8
        );
    }

    #[test]
    fn matching_token_without_prepared_draw_never_acknowledges_even_on_retry() {
        let (mut app, entity, token, publication) = retired_app(8);
        for _ in 0..2 {
            inject(&mut app, entity, publication, token, 8);
            encode_view(&app, 8);
            assert!(accept_frame(&mut app));
            assert!(!accept_frame(&mut app));
            assert_pending(&app, entity, publication);
        }
    }

    #[test]
    fn late_receipt_after_duplicate_leave_cannot_recreate_or_ack_a_new_owner() {
        let (mut app, entity, token, publication) = retired_app(8);
        inject(&mut app, entity, publication, token, 8);
        remove(app.world_mut(), entity);
        remove(app.world_mut(), entity);
        app.world_mut().despawn(entity);
        assert_eq!(stats(app.world())["trackedProducerEntities"], 0);
        encode_view(&app, 8);
        accept_frame(&mut app);
        assert_eq!(stats(app.world())["trackedProducerEntities"], 0);

        let replacement = app
            .world_mut()
            .spawn(crate::world_scene::ViewPacket {
                revision: token.revision,
                resource_generation: token.resource_generation,
                ..Default::default()
            })
            .id();
        assert_ne!(replacement, entity);
        app.world_mut()
            .resource_mut::<crate::views::Handles>()
            .models
            .insert(7, replacement);
        mark_domains(app.world_mut(), replacement, Domains::ALL);
        let pending = app
            .world()
            .resource::<Queue>()
            .pending_publication(replacement)
            .unwrap();
        encode_view(&app, 8);
        accept_frame(&mut app);
        assert_pending(&app, replacement, pending);
        assert_eq!(stats(app.world())["trackedProducerEntities"], 1);
    }
}
