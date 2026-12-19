use openkart_runtime::host::ghost::{encode_ksv_bytes, synthetic_ksv, CompetitionIdentity};
use openkart_runtime::{RaceMode, SpeedGrade};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "openkart-ghost-int-{}-{id}-{label}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn ghost_store_round_trip_and_pose_sampling_advance_with_elapsed_ms() {
    let temp = TempDir::new("store");
    let playback = synthetic_ksv(
        "village_R01",
        2_000,
        &[
            (0, 0, 0, 0),
            (10, 100, 0, 0),
            (20, 200, 0, 0),
            (30, 300, 0, 0),
        ],
    )
    .unwrap();
    let bytes = encode_ksv_bytes(playback.info(), playback.ceiling()).unwrap();
    let competition = CompetitionIdentity::new(
        "p3553",
        "village_R01",
        SpeedGrade::Standard,
        3,
        RaceMode::TimeAttack,
    );
    let path = temp.path().join("legacy.ksv");
    fs::write(&path, bytes).unwrap();
    let loaded = competition.import(&path).unwrap();
    assert_eq!(loaded.best_time_ms(), 2_000);
    assert_eq!(loaded.samples(), 4);

    let mut sampler = loaded.sampler().unwrap();
    let first = sampler.sample(0.0).unwrap();
    let middle = sampler.sample(1_000.0).unwrap();
    let last = sampler.sample(2_000.0).unwrap();
    assert!(first.position[0] < middle.position[0]);
    assert!(middle.position[0] < last.position[0]);
    assert!((first.time_ms - 0.0).abs() < 1e-6);
    assert!((middle.time_ms - 1_000.0).abs() < 1e-6);
    assert!((last.time_ms - 2_000.0).abs() < 1e-6);
    for sample in [&first, &middle, &last] {
        assert!(sample.position.iter().all(|value| value.is_finite()));
        assert!(sample.basis.iter().flatten().all(|value| value.is_finite()));
        assert!(sample.wheel_steer.is_finite());
        assert!(sample.wheel_spin_speed.is_finite());
        assert!(sample.animation_state < 32);
    }
}

#[test]
fn explicit_invalid_ghost_files_fail_loudly() {
    let temp = TempDir::new("invalid");
    let missing = temp.path().join("missing-run.ksv");
    let error = openkart_runtime::host::ghost::GhostPlayback::from_file(&missing).unwrap_err();
    assert!(error.contains("missing-run.ksv"), "{error}");
    let corrupt = temp.path().join("corrupt-run.ksv");
    fs::write(&corrupt, b"this is not a KSV file").unwrap();
    let error = openkart_runtime::host::ghost::GhostPlayback::from_file(&corrupt).unwrap_err();
    assert!(error.contains("corrupt-run.ksv"), "{error}");
    assert!(error.contains("KSV"), "{error}");
}
