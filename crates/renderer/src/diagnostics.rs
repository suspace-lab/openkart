//! Opt-in CPU diagnostics. This module and every hook disappear from normal builds.
use bevy::platform::time::Instant;
use std::cell::RefCell;
// Slots 0..19 remain compatible with the original bounded probes. Timings are
// inclusive CPU wall time and overlap: appUpdate contains extraction/encoding;
// they are never GPU completion times or additive frame-cost percentages.
pub const LABELS: [&str; 41] = [
    "actorPose",
    "surfaceAcquire",
    "appUpdateInclusive",
    "presentAndAcknowledge",
    "compatViewPrepare",
    "legacyPanelEncode",
    "legacyUiEncode",
    "portGraphEncode",
    "frameBodyInclusive",
    "portOwnerAndUiSnapshots",
    "portPrepare",
    "portFinishAndUiCleanup",
    "portFrameInclusive",
    "residentWorldPrepareAndUpload",
    "worldTextureRefresh",
    "worldUniformStage",
    "worldGeometryUpload",
    "worldUniformQueueAndFinish",
    "portPresentEncode",
    "worldDrawEncode",
    "worldSceneFrameInclusive",
    "worldPrepareActors",
    "worldSourceHierarchy",
    "worldSourceCullCallbacks",
    "worldOutlines",
    "worldDrawUniformAndSort",
    "renderBoundaryInclusive",
    "renderSetInclusive",
    "mainScheduleInclusive",
    "bevyGraphTraversalInclusive",
    "bevyCommandBufferTasks",
    "bevyQueueSubmit",
    "bevyPresentCleanup",
    "parameterBankPack",
    "parameterBankCompare",
    "parameterBankQueueWrite",
    "parameterBankShadowAccept",
    "residentPacketCapture",
    "residentPacketRelease",
    "compatPacketCapture",
    "compatPacketRelease",
];
const SLOTS: usize = LABELS.len();

// The guard closes successful, rejected and early-return diagnostic scopes.
// All callers and this module are cfg-gated out of production artifacts.
pub struct Span {
    slot: usize,
    start: Option<Instant>,
}
pub fn span(slot: usize) -> Span {
    Span {
        slot,
        start: start(),
    }
}
impl Drop for Span {
    fn drop(&mut self) {
        end(self.slot, self.start.take());
    }
}
struct Trace {
    enabled: bool,
    sums: [f64; SLOTS],
    counts: [u32; SLOTS],
    uploads: [[u64; 5]; 4],
    present_groups: [u64; 2],
    parent_inverse: [u64; 2],
    enabled_scratch: [u64; 3],
    columns: [u64; 3],
    upload_cache: [[u64; 4]; 4],
    extraction: [[[u64; 8]; 2]; 2],
    parameters: [[u64; 5]; 3],
}
thread_local! {static TRACE:RefCell<Trace>=const{RefCell::new(Trace{enabled:false,sums:[0.;SLOTS],counts:[0;SLOTS],uploads:[[0;5];4],present_groups:[0;2],parent_inverse:[0;2],enabled_scratch:[0;3],columns:[0;3],upload_cache:[[0;4];4],extraction:[[[0;8];2];2],parameters:[[0;5];3]})};}
pub fn enable(enabled: bool) {
    TRACE.with(|trace| {
        *trace.borrow_mut() = Trace {
            enabled,
            sums: [0.; SLOTS],
            counts: [0; SLOTS],
            uploads: [[0; 5]; 4],
            present_groups: [0; 2],
            parent_inverse: [0; 2],
            enabled_scratch: [0; 3],
            columns: [0; 3],
            upload_cache: [[0; 4]; 4],
            extraction: [[[0; 8]; 2]; 2],
            parameters: [[0; 5]; 3],
        }
    });
}
pub fn start() -> Option<Instant> {
    TRACE
        .with(|trace| trace.borrow().enabled)
        .then(Instant::now)
}
pub fn end(slot: usize, start: Option<Instant>) {
    if let Some(start) = start {
        let ms = start.elapsed().as_secs_f64() * 1000.;
        TRACE.with(|trace| {
            let mut trace = trace.borrow_mut();
            trace.sums[slot] += ms;
            trace.counts[slot] += 1;
        });
    }
}
pub fn read() -> Vec<f64> {
    TRACE.with(|trace| {
        let trace = trace.borrow();
        let mut values = Vec::with_capacity(SLOTS * 2);
        for i in 0..SLOTS {
            values.push(trace.sums[i]);
            values.push(trace.counts[i] as f64);
        }
        values
    })
}

/// Diagnostic accounting only: expected bytes are the original full-write
/// policy for this update, not an independently executed bandwidth benchmark.
/// Zero-byte writes cannot be inferred from bytes; nonemptyWrites is explicit.
pub fn upload(kind: usize, expected: usize, actual: usize) {
    upload_writes(kind, expected, actual, usize::from(actual != 0));
}
/// An update can emit several bank writes; requests remain update counts.
pub fn upload_writes(kind: usize, expected: usize, actual: usize, writes: usize) {
    TRACE.with(|cell| {
        let mut trace = cell.borrow_mut();
        if !trace.enabled {
            return;
        }
        let values = &mut trace.uploads[kind];
        values[0] += expected as u64;
        values[1] += actual as u64;
        values[2] += writes as u64;
        values[3] += u64::from(expected != 0 && actual == 0);
        values[4] += 1;
    });
}
pub fn present_group(created: bool) {
    TRACE.with(|cell| {
        let mut trace = cell.borrow_mut();
        if trace.enabled {
            trace.present_groups[usize::from(!created)] += 1;
        }
    });
}
pub fn parent_inverse(hit: bool) {
    TRACE.with(|cell| {
        let mut trace = cell.borrow_mut();
        if trace.enabled {
            trace.parent_inverse[0] += 1;
            trace.parent_inverse[1] += u64::from(hit);
        }
    });
}
pub fn counters() -> String {
    TRACE.with(|cell| {
        let trace = cell.borrow();
        let names = ["uniform", "dynamicVertex", "dynamicIndex", "skinPalette"];
        let uploads: Vec<_> = names.iter().zip(&trace.uploads).map(|(kind, values)| serde_json::json!({
            "kind": kind, "expectedFullBytes": values[0], "uploadedBytes": values[1],
            "nonemptyWrites": values[2], "skips": values[3], "requests": values[4]
        })).collect();
        let upload_cache: Vec<_> = names.iter().zip(&trace.upload_cache).map(|(kind, values)| serde_json::json!({
            "kind":kind,"revisionRequests":values[0],"revisionHits":values[1],
            "byteFallbackRequests":values[2],"byteFallbackHits":values[3]
        })).collect();
        let fields = ["columnLeases", "columnElements", "assetLeases", "geometryRows", "materialRows", "drawRows", "otherMetadataRows", "paintScalars"];
        let extraction: Vec<_> = ["resident", "compat"].iter().zip(&trace.extraction).map(|(kind, actions)| {
            let action = |values: &[u64;8]| fields.iter().zip(values).map(|(key,value)| (key.to_string(),serde_json::json!(value))).collect::<serde_json::Map<String,serde_json::Value>>();
            serde_json::json!({"kind":kind,"captured":action(&actions[0]),"released":action(&actions[1])})
        }).collect();
        let parameters: Vec<_> = ["camera", "object", "material"].iter().zip(&trace.parameters).map(|(kind,values)| serde_json::json!({
            "kind":kind,"requests":values[0],"expandedDrawRows":values[1],"packedRows":values[2],"uploadedBytes":values[3],"nonemptyWrites":values[4]
        })).collect();
        serde_json::json!({"schema":1,"sceneEnabledScratch":{"requests":trace.enabled_scratch[0],"capacityGrowth":trace.enabled_scratch[1],"words":trace.enabled_scratch[2]},"parentInverse":{"requests":trace.parent_inverse[0],"hits":trace.parent_inverse[1],"misses":trace.parent_inverse[0]-trace.parent_inverse[1]},"uploads":uploads,"presentGroups":{
            "created":trace.present_groups[0],"reused":trace.present_groups[1]
        },"columnBorrows":{"mutableBorrows":trace.columns[0],"cowClones":trace.columns[1],"copiedElements":trace.columns[2]},"uploadCache":upload_cache,"extraction":extraction,"parameterBanks":parameters,
        "scope":"Enabled diagnostic window only; overlapping CPU spans include observer overhead. Full-write bytes are a policy reference, not separate A/B. Column COW elements are not bytes. Extraction counts accumulated snapshot leases and metadata rows, not distinct allocations or copied bytes; blur-internal private arrays are not itemized. Zero-byte calls are not counted by nonemptyWrites."}).to_string()
    })
}

pub fn column_borrow(cow: bool, elements: usize) {
    TRACE.with(|cell| {
        let mut trace = cell.borrow_mut();
        if trace.enabled {
            trace.columns[0] += 1;
            trace.columns[1] += u64::from(cow);
            if cow {
                trace.columns[2] += elements as u64;
            }
        }
    });
}
pub fn upload_revision_lookup(kind: u8, hit: bool) {
    TRACE.with(|cell| {
        let mut trace = cell.borrow_mut();
        if trace.enabled {
            trace.upload_cache[kind as usize][0] += 1;
            trace.upload_cache[kind as usize][1] += u64::from(hit);
        }
    });
}
pub fn upload_byte_fallback(kind: u8, hit: bool) {
    TRACE.with(|cell| {
        let mut trace = cell.borrow_mut();
        if trace.enabled {
            trace.upload_cache[kind as usize][2] += 1;
            trace.upload_cache[kind as usize][3] += u64::from(hit);
        }
    });
}
pub fn extraction_snapshot(kind: usize, release: bool, counts: [u64; 8]) {
    TRACE.with(|cell| {
        let mut trace = cell.borrow_mut();
        if trace.enabled {
            for (sum, count) in trace.extraction[kind][usize::from(release)]
                .iter_mut()
                .zip(counts)
            {
                *sum += count;
            }
        }
    });
}
pub fn parameter_bank(kind: usize, expanded: usize, rows: usize, uploaded: usize) {
    TRACE.with(|cell| {
        let mut trace = cell.borrow_mut();
        if trace.enabled {
            let values = &mut trace.parameters[kind];
            values[0] += 1;
            values[1] += expanded as u64;
            values[2] += rows as u64;
            values[3] += uploaded as u64;
            values[4] += u64::from(uploaded != 0);
        }
    });
}

pub fn enabled_scratch(before: usize, after: usize, words: usize) {
    TRACE.with(|cell| {
        let mut trace = cell.borrow_mut();
        if trace.enabled {
            trace.enabled_scratch[0] += 1;
            trace.enabled_scratch[1] += u64::from(after > before);
            trace.enabled_scratch[2] += words as u64;
        }
    });
}
