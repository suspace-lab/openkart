use super::*;
use openkart_runtime::host::ghost::{GhostPlayback, GhostSampler};
use openkart_runtime::host::ghost::{MAX_KSV_FILE_BYTES, MAX_KSV_SAMPLES};
use std::io::Read;
#[derive(Debug, Subcommand)]
pub enum Api {
    /// Inspect a bounded KSV without private text.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Inspect {
        /// Local KSV replay file.
        #[arg(long)]
        file: PathBuf,
    },
    /// Sample a zero-based rider at playback time.
    #[command(after_help=include_str!("../../help/machine.zh-CN.md"))]
    Sample {
        /// Local KSV replay file.
        #[arg(long)]
        file: PathBuf,
        /// Playback position in milliseconds.
        #[arg(long)]
        at_ms: u32,
        /// Zero-based rider index in this replay.
        #[arg(long,default_value_t=0,value_parser=clap::value_parser!(u8).range(0..8))]
        rider: u8,
    },
}
pub(super) fn execute(cmd: Api) -> Result<Value, Failure> {
    let file = match &cmd {
        Api::Inspect { file } | Api::Sample { file, .. } => file,
    };
    let invalid = || {
        Failure::new(
            4,
            "invalid_replay",
            "Invalid KSV container, timing, rotation or sample limit",
            Some("--file"),
        )
    };
    let mut bytes = Vec::new();
    files::open(file, "--file")?
        .as_file()
        .take(MAX_KSV_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Failure::new(6, "io_error", "Cannot read replay", Some("--file")))?;
    let g = GhostPlayback::from_ksv_bytes(&bytes).map_err(|_| invalid())?;
    if g.samples() > MAX_KSV_SAMPLES {
        return Err(invalid());
    }
    let offset = g.time_offset_ms();
    let duration = |w: &[f64]| (w[w.len() - 9] * 100. - offset).max(0.);
    let mut out = json!({"version":g.info()["headerVersion"],"timeOffsetMs":offset,"durationMs":g.drivers().map(|(w,_)|duration(w)).fold(0.,f64::max),
 "sources":{"trajectory":"recorded","durationMs":"derived","inputs":"unavailable","telemetry":"unavailable"}});
    match cmd {
        Api::Inspect { .. } => {
            out["schema"] = json!("openkart.replay-inspect/1");
            out["riders"] = json!(g
                .drivers()
                .enumerate()
                .map(|(i, (w, _))| json!({"index":i,"samples":w.len()/9,"durationMs":duration(w)}))
                .collect::<Vec<_>>());
        }
        Api::Sample { rider, at_ms, .. } => {
            let (w, _) = g
                .drivers()
                .nth(rider.into())
                .ok_or_else(|| Failure::new(3, "not_found", "Unknown rider", Some("--rider")))?;
            if f64::from(at_ms) > duration(w) {
                return Err(Failure::new(
                    4,
                    "out_of_range",
                    "Time exceeds rider duration",
                    Some("--at-ms"),
                ));
            }
            let pose = GhostSampler::new(w, offset)
                .and_then(|mut s| s.sample(at_ms.into()))
                .map_err(|_| invalid())?;
            out["schema"] = json!("openkart.replay-sample/1");
            out["rider"] = json!(rider);
            out["atMs"] = json!(at_ms);
            out["pose"] = json!({"position":pose.position,"basis":pose.basis,"velocity":pose.velocity,"speedKmh":pose.speed_kmh,"status":pose.status,"visible":pose.visible});
            out["sources"]["pose"] = json!("derived");
            out["sources"]["status"] = json!("recorded");
        }
    }
    Ok(out)
}
