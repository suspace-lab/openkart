//! The production scene and surface copies have one submission owner: Bevy's
//! RenderGraph runner. This node records prepared uploads and draws but never
//! submits a command buffer or acknowledges a producer publication.
use bevy::{
    prelude::*,
    render::{
        render_graph::{Node, NodeRunError, RenderGraphContext, RenderLabel},
        renderer::{RenderContext, RenderDevice, RenderQueue},
    },
};
use std::{
    collections::BTreeSet,
    sync::{atomic::Ordering, Mutex},
};

pub const CANDIDATE: &str = "native-scene-bevy-playable-20261115";

#[derive(Debug, Hash, PartialEq, Eq, Clone, RenderLabel)]
pub(crate) struct NativeScenePass;

/// A surface-only composition still runs the real graph, without entering the
/// Main World schedule or advancing the simulation/animation clocks.
#[derive(Resource, Default)]
pub(crate) struct SurfacePresentation(pub Option<SurfaceRequest>);
pub(crate) struct SurfaceRequest {
    pub image: u32,
    pub region: Option<Vec<u32>>,
}

#[derive(Default)]
pub(crate) struct EncodedPasses {
    pub world: u64,
    pub hud: u64,
    pub special: u64,
    pub offscreen: u64,
    pub views: BTreeSet<u32>,
    pub hud_fingerprint: Option<u64>,
}

/// Keep correctness receipts typed on the hot path. JSON is an on-demand
/// diagnostic projection, never the publication journal or its authority.
#[derive(Clone, Copy)]
pub(crate) struct AcceptedView {
    pub view: u32,
    pub token: crate::gpu_publication::Token,
}
struct AcceptedFrame {
    frame: u64,
    generation: u64,
    views: Vec<AcceptedView>,
}

#[derive(Default)]
struct Counters {
    graph_runs: u64,
    submitted_frames: u64,
    world_passes: u64,
    hud_passes: u64,
    special_passes: u64,
    offscreen_passes: u64,
    generation: u64,
    encoded: bool,
    accepted: bool,
    views: BTreeSet<u32>,
    failure: Option<&'static str>,
    hud_revision: u64,
    hud_fingerprint: Option<u64>,
    receipt: Option<AcceptedFrame>,
    capture_content: bool,
}

#[derive(Resource, Default)]
pub(crate) struct Evidence(Mutex<Counters>);
impl Evidence {
    /// Explicit collection controls only content hashing. Encoding, failures,
    /// drawn views, generation and exact accepted tokens are always retained.
    pub(crate) fn capture_content(&self, enabled: bool) {
        let mut c = self.0.lock().unwrap();
        c.capture_content = enabled;
        if !enabled {
            c.hud_fingerprint = None;
        }
    }
    pub(crate) fn captures_content(&self) -> bool {
        self.0.lock().unwrap().capture_content
    }
    pub(crate) fn begin(&self, generation: u64) {
        let mut c = self.0.lock().unwrap();
        c.encoded = false;
        c.accepted = false;
        c.failure = None;
        c.views.clear();
        if c.generation != generation {
            c.receipt = None;
            c.hud_fingerprint = None;
        }
        c.generation = generation;
    }
    pub(crate) fn encoded(&self, generation: u64, passes: EncodedPasses) {
        let mut c = self.0.lock().unwrap();
        if c.generation != generation || c.encoded {
            c.failure = Some("Native scene graph executed with a stale or duplicate frame");
            return;
        }
        c.encoded = true;
        c.graph_runs += 1;
        c.world_passes += passes.world;
        c.hud_passes += passes.hud;
        c.special_passes += passes.special;
        c.offscreen_passes += passes.offscreen;
        c.views = passes.views;
        if passes.hud != 0 {
            // An uncollected new HUD must not expose an older frame's hash.
            c.hud_fingerprint = passes.hud_fingerprint;
            c.hud_revision += 1;
        }
    }
    fn fail(&self, message: &'static str) {
        self.0.lock().unwrap().failure = Some(message);
    }
    pub(crate) fn failure(&self) -> Option<&'static str> {
        let c = self.0.lock().unwrap();
        c.failure
            .or((!c.encoded).then_some("Native scene graph did not encode this frame"))
    }
    /// Open the just-executed graph result for finalization at most once.
    /// Call only after host health/presentation checks have succeeded.
    pub(crate) fn accept(
        &self,
        generation: u64,
        accept_views: impl FnOnce(&BTreeSet<u32>) -> Vec<AcceptedView>,
    ) -> bool {
        let mut c = self.0.lock().unwrap();
        if !c.encoded || c.accepted || c.failure.is_some() || c.generation != generation {
            return false;
        }
        let views = accept_views(&c.views);
        c.accepted = true;
        c.submitted_frames += 1;
        // A later surface-only copy is a real submission, but does not redraw
        // or acknowledge the scene. Preserve the scene receipt's original frame.
        if !views.is_empty() {
            c.receipt = Some(AcceptedFrame {
                frame: c.submitted_frames,
                generation,
                views,
            });
        }
        true
    }
    pub(crate) fn retire_view(&self, view: u32) {
        let mut c = self.0.lock().unwrap();
        c.views.remove(&view);
        if c.receipt
            .as_ref()
            .is_some_and(|receipt| receipt.views.iter().any(|row| row.view == view))
        {
            c.receipt = None;
        }
    }
    pub(crate) fn invalidate(&self, generation: u64) {
        let mut c = self.0.lock().unwrap();
        c.generation = generation;
        c.encoded = false;
        c.accepted = false;
        c.views.clear();
        c.receipt = None;
        c.hud_fingerprint = None;
    }
    pub(crate) fn snapshot(&self, resources: serde_json::Value) -> serde_json::Value {
        let c = self.0.lock().unwrap();
        let receipt = c.receipt.as_ref().map(|receipt| {
            let views = receipt.views.iter().map(|row| {
                let token = serde_json::json!({"revision":row.token.revision,
                    "resourceGeneration":row.token.resource_generation});
                serde_json::json!({"view":row.view,"revision":row.token.revision,
                    "resourceGeneration":row.token.resource_generation,
                    "preparedToken":token,"acknowledgedToken":token})
            }).collect::<Vec<_>>();
            serde_json::json!({"frame":receipt.frame,"gpuGeneration":receipt.generation,"views":views})
        });
        serde_json::json!({"schema":1,"candidate":CANDIDATE,
            "submitOwner":"bevy-render-graph","node":"NativeScenePass",
            "graphRuns":c.graph_runs,"submittedFrames":c.submitted_frames,
            "worldPasses":c.world_passes,"hudPasses":c.hud_passes,
            "specialPasses":c.special_passes,"offscreenPasses":c.offscreen_passes,
            // There is no direct-submit or compatibility-render branch in this
            // candidate. The source/build guard independently enforces that.
            "directSubmissions":0,"legacyFallbacks":0,"resources":resources,
            "lastGraph":{"gpuGeneration":c.generation,"encoded":c.encoded,
                "drawnViews":c.views,"failure":c.failure},
            "frameReceipt":receipt,"hud":{"revision":c.hud_revision,"captureEnabled":c.capture_content,
                "contentFingerprint":c.hud_fingerprint.map(|v|format!("{v:016x}"))},
            "receiptScope":"Last accepted native scene encoding and current prepared objects, retaining its original frame across surface-only copies; not a GPU fence"})
    }
}

pub(crate) struct NativeSceneNode;
impl Node for NativeSceneNode {
    fn run<'w>(
        &self,
        _: &mut RenderGraphContext,
        context: &mut RenderContext<'w>,
        world: &'w World,
    ) -> Result<(), NodeRunError> {
        let state = world.resource::<crate::DrawState>();
        // Prepare accepts each recorded prefix independently. Drain it before
        // any early return, including surface-less updates and rejected views.
        #[cfg(target_os = "macos")]
        state
            .scene_assets
            .uploads
            .lock()
            .unwrap()
            .encode(context.command_encoder());
        let Some(surface) = state.view.as_ref() else {
            return Ok(());
        };
        let evidence = world.resource::<Evidence>();
        let port = world.resource::<crate::render_port::Port>();
        let device = world.resource::<RenderDevice>();
        let passes = if let Some(request) = &world.resource::<SurfacePresentation>().0 {
            let result = if let Some(region) = &request.region {
                port.present_region(
                    device.wgpu_device(),
                    world.resource::<RenderQueue>(),
                    context.command_encoder(),
                    surface,
                    state.surface_size,
                    request.image,
                    region,
                )
            } else {
                port.present_image(
                    device.wgpu_device(),
                    context.command_encoder(),
                    surface,
                    request.image,
                )
            };
            if result.is_err() {
                evidence.fail("Native graph surface composition rejected its prepared target");
                return Ok(());
            }
            EncodedPasses {
                special: 1,
                ..Default::default()
            }
        } else {
            let extracted = world.resource::<crate::world_scene::ExtractedViews>();
            if extracted.failure().is_some() {
                return Ok(());
            }
            let Some(prepared) = extracted.prepared(state.gpu_generation) else {
                evidence.fail("Native scene frame was not admitted before graph execution");
                return Ok(());
            };
            if !port.active() {
                evidence.fail("Legacy scene rendering is disabled; publish a native composition");
                return Ok(());
            }
            #[cfg(feature = "diagnostics")]
            let _trace = crate::diagnostics::span(7);
            port.render(
                device.wgpu_device(),
                context.command_encoder(),
                surface,
                world,
                prepared,
            )?
        };
        evidence.encoded(state.gpu_generation, passes);
        state.frames.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// FNV-1a of bytes actually supplied to a prepared consumer. Used for bounded
/// evidence, never for resource identity, reuse, or publication decisions.
pub(crate) fn fingerprint(mut hash: u64, bytes: &[u8]) -> u64 {
    for byte in bytes {
        hash = (hash ^ *byte as u64).wrapping_mul(0x100000001b3);
    }
    hash
}
pub(crate) const HASH_SEED: u64 = 0xcbf29ce484222325;

/// Lazy by construction: disabled collection never visits the content bytes.
pub(crate) fn capture_fingerprint(enabled: bool, collect: impl FnOnce() -> u64) -> Option<u64> {
    enabled.then(collect)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostics_off_and_on_keep_exact_publication_and_structured_receipts() {
        use crate::gpu_publication::{journal::Journal, ConsumerCursor, Domains, Token};
        let mut receipts = Vec::new();
        for enabled in [false, true] {
            let evidence = Evidence::default();
            evidence.capture_content(enabled);
            let token = Token {
                revision: 12,
                resource_generation: 3,
            };
            let mut queue = Journal::default();
            queue.mark_domains(7, Domains::TRANSFORM | Domains::MATERIAL);
            let publication = queue.pending_publication(&7).unwrap();
            let mut cursor = ConsumerCursor::default();
            cursor.prepared(4, token);
            assert!(
                !cursor.submitted(3, token),
                "capture must never permit an old generation"
            );
            assert!(queue.pending_publication(&7).is_some());
            evidence.begin(4);
            let collected = std::cell::Cell::new(0);
            let hash = capture_fingerprint(evidence.captures_content(), || {
                collected.set(collected.get() + 1);
                fingerprint(HASH_SEED, b"actual submitted HUD input")
            });
            evidence.encoded(
                4,
                EncodedPasses {
                    world: 1,
                    hud: 1,
                    views: [7].into(),
                    hud_fingerprint: hash,
                    ..Default::default()
                },
            );
            assert!(evidence.failure().is_none());
            assert!(cursor.submitted(4, token));
            assert!(queue.acknowledge_publication(&7, publication, publication.domains));
            assert!(evidence.accept(4, |_| vec![AcceptedView { view: 7, token }]));
            assert_eq!(collected.get(), usize::from(enabled));
            assert!(queue.pending_publication(&7).is_none());
            let snapshot = evidence.snapshot(serde_json::json!({}));
            assert_eq!(snapshot["graphRuns"], 1);
            assert_eq!(snapshot["submittedFrames"], 1);
            assert_eq!(snapshot["lastGraph"]["drawnViews"], serde_json::json!([7]));
            assert_eq!(snapshot["hud"]["revision"], 1);
            assert_eq!(snapshot["hud"]["contentFingerprint"].is_string(), enabled);
            assert_eq!(
                snapshot["frameReceipt"]["views"][0]["preparedToken"],
                snapshot["frameReceipt"]["views"][0]["acknowledgedToken"]
            );
            receipts.push(snapshot["frameReceipt"].clone());
        }
        assert_eq!(receipts[0], receipts[1]);
    }
    #[test]
    fn disabling_capture_clears_old_content_but_preserves_failure_and_generation_guards() {
        let evidence = Evidence::default();
        evidence.capture_content(true);
        evidence.begin(8);
        evidence.encoded(
            8,
            EncodedPasses {
                hud: 1,
                hud_fingerprint: Some(123),
                ..Default::default()
            },
        );
        assert!(evidence.accept(8, |_| Vec::new()));
        evidence.capture_content(false);
        let snapshot = evidence.snapshot(serde_json::json!({}));
        assert!(snapshot["hud"]["contentFingerprint"].is_null());
        assert_eq!(snapshot["submittedFrames"], 1);
        evidence.begin(9);
        evidence.encoded(8, EncodedPasses::default());
        assert_eq!(
            evidence.failure(),
            Some("Native scene graph executed with a stale or duplicate frame")
        );
        assert_eq!(
            evidence.snapshot(serde_json::json!({}))["submittedFrames"],
            1
        );
        evidence.begin(9);
        evidence.encoded(9, EncodedPasses::default());
        evidence.encoded(9, EncodedPasses::default());
        assert!(evidence.failure().is_some());
        evidence.invalidate(10);
        assert_eq!(
            evidence.snapshot(serde_json::json!({}))["lastGraph"]["drawnViews"],
            serde_json::json!([])
        );
        assert!(evidence.snapshot(serde_json::json!({}))["frameReceipt"].is_null());
    }
    #[test]
    fn only_a_successful_current_encoding_can_finalize_once() {
        let evidence = Evidence::default();
        fn reject(_: &BTreeSet<u32>) -> Vec<AcceptedView> {
            panic!("Rejected graph must not change publication state");
        }
        evidence.begin(3);
        assert!(!evidence.accept(3, reject));
        evidence.encoded(3, EncodedPasses::default());
        assert!(!evidence.accept(2, reject));
        evidence.fail("encoding failed");
        assert!(!evidence.accept(3, reject));
        evidence.begin(3);
        evidence.encoded(
            3,
            EncodedPasses {
                views: [7, 9].into(),
                ..Default::default()
            },
        );
        assert!(evidence.accept(3, |drawn| {
            assert!(drawn.iter().copied().eq([7, 9]));
            Vec::new()
        }));
        assert!(!evidence.accept(3, reject));
        assert_eq!(
            evidence.snapshot(serde_json::json!({}))["submittedFrames"],
            1
        );
    }
    #[test]
    fn final_surface_copies_preserve_scene_receipt_and_teardown_invalidates_it() {
        let evidence = Evidence::default();
        evidence.begin(4);
        evidence.encoded(
            4,
            EncodedPasses {
                world: 1,
                views: [7].into(),
                ..Default::default()
            },
        );
        assert!(evidence.accept(4, |_| vec![AcceptedView {
            view: 7,
            token: crate::gpu_publication::Token {
                revision: 3,
                resource_generation: 2
            }
        }]));
        for _ in 0..3 {
            evidence.begin(4);
            evidence.encoded(
                4,
                EncodedPasses {
                    special: 1,
                    ..Default::default()
                },
            );
            assert!(evidence.accept(4, |_| Vec::new()));
        }
        let snapshot = evidence.snapshot(serde_json::json!({}));
        assert_eq!(snapshot["submittedFrames"], 4);
        assert_eq!(snapshot["frameReceipt"]["frame"], 1);
        assert_eq!(snapshot["frameReceipt"]["views"][0]["view"], 7);
        evidence.retire_view(8);
        assert_eq!(
            evidence.snapshot(serde_json::json!({}))["frameReceipt"]["frame"],
            1
        );
        evidence.retire_view(7);
        assert!(evidence.snapshot(serde_json::json!({}))["frameReceipt"].is_null());
        evidence.begin(5);
        assert_eq!(
            evidence.snapshot(serde_json::json!({}))["lastGraph"]["drawnViews"],
            serde_json::json!([])
        );
    }
}
