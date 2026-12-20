//! Versioned local subscription. Keep all JSON and blocking I/O off the race thread.
mod pipe;

use openkart_runtime::{
    session::{self, Observer},
    Outcome,
};
use serde_json::{json, Value};
use std::{
    io::{self, Write},
    sync::mpsc,
    thread,
    time::Duration,
};

pub(super) const SCHEMA: &str = "openkart.session/1";

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub enum Scope {
    Lifecycle,
    Drive,
}

pub(super) fn preview_contract() -> Value {
    let backends: &[&str] = if cfg!(target_os = "macos") {
        &["metalIOSurface"]
    } else if cfg!(windows) {
        &["dx12SharedHandle"]
    } else if cfg!(target_os = "linux") {
        &["vulkanOpaqueFd"]
    } else {
        &[]
    };
    let mut preview = json!({"schema":"openkart.preview/1","flag":"--preview-v1","backends":backends,
           "desktopOnly":true,"slots":3,"frameBytes":64,"releaseBytes":24,
           "origin":"topLeft","hud":true,"formats":["bgra8unorm","rgba8unorm"]});
    if cfg!(target_os = "linux") {
        preview["transport"] = json!("unixSeqpacket");
        preview["packetBytes"] = json!(112);
    }
    preview
}

pub(super) fn contract() -> Value {
    json!({
        "schema": SCHEMA, "driveSchema":session::SCHEMA,
        "transport":"inheritedPipe", "encoding":"jsonl", "flag":"--events-v1",
        "direction":"outbound", "defaultScope":"drive",
        "scopes":{"lifecycle":["lifecycle"],"drive":["lifecycle","observation","actionMask"]},
        "envelope":["schema","type","sessionId","seq","episode","simMs"],
        "endFields":["outcome","hostCalls","episodeAdvances","observationComplete","observationReason","coalescedSteps","summaryWritten"],
        "outcomes":["finished","quit","tickLimit","error"],
        "observationFields":["position","velocity","forward","right","up","speedKmh",
            "lap","section","distance","slots","gauge","boosterState","grounded",
            "wrongWay","finished","drifting","crashes","phase","elapsedMs","resetKart","ahead"],
        "statusFields":["advanced","ticks","collisions","driftStarts","terminated","truncated","finishMs"],
        "events":["hello","started","step","paused","resumed","retry","reset","finished","previewUnavailable","unavailable","end"],
        "sampleIntervalMs":session::SAMPLE_INTERVAL_MS, "observationWidth":session::WIDTH,
        "aheadDistances":session::DISTANCES,
        "actionBits":["forward","brake","left","right","drift","boost","instantBoost","swap"]
    })
}

pub(super) struct Receipt {
    pub outcome: Outcome,
    pub written: Result<(), String>,
}

pub(super) fn run(
    pipe: Option<usize>,
    scope: Scope,
    preview: Option<String>,
    headless: bool,
    launch: impl FnOnce(session::Outputs) -> Result<Receipt, String>,
) -> Result<(), String> {
    #[cfg(windows)]
    if let (Some(event), Some(endpoint)) = (
        pipe,
        preview.as_deref().and_then(|s| s.parse::<usize>().ok()),
    ) {
        // SAFETY: object identity comparison only, both handles remain borrowed.
        if event == endpoint
            || unsafe {
                windows_sys::Win32::Foundation::CompareObjectHandles(event as _, endpoint as _)
            } != 0
        {
            return Err("preview and events require separate pipes".into());
        }
    }
    let preview = preview
        .as_deref()
        .map(session::Preview::connect)
        .transpose()?;
    let Some(pipe) = pipe else {
        return launch(session::Outputs {
            observer: None,
            preview,
        })
        .and_then(|receipt| receipt.written);
    };
    let file =
        pipe::writer(pipe).map_err(|_| "expected a dedicated inherited writable event pipe")?;
    let (observer, recv) = match scope {
        Scope::Lifecycle => Observer::lifecycle(),
        Scope::Drive => Observer::subscribe(),
    };
    let (ready_tx, ready_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    thread::Builder::new()
        .name("session-events".into())
        .spawn(move || {
            let _ = publish(file, scope, headless, recv, result_rx, ready_tx);
            let _ = done_tx.send(());
        })
        .map_err(|e| format!("cannot start event writer: {e}"))?;
    ready_rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|e| match e {
            mpsc::RecvTimeoutError::Timeout => "session hello timed out before loading",
            mpsc::RecvTimeoutError::Disconnected => "cannot write session hello before loading",
        })?;
    let result = launch(session::Outputs {
        observer: Some(observer),
        preview,
    });
    let _ = result_tx.send(result.as_ref().ok().map(|r| (r.outcome, r.written.is_ok())));
    // Give a healthy reader time to consume the terminal record. A stalled
    // pipe is never joined, including on errors or window close.
    let _ = done_rx.recv_timeout(Duration::from_millis(200));
    result.and_then(|r| r.written)
}

fn publish(
    mut file: impl Write,
    scope: Scope,
    headless: bool,
    mut events: session::Events,
    result: mpsc::Receiver<Option<(Outcome, bool)>>,
    ready: mpsc::Sender<()>,
) -> io::Result<()> {
    let mut seq = 0u64;
    let mut write = |mut record: Value, stamp: session::Progress| -> io::Result<()> {
        record["schema"] = json!(SCHEMA);
        record["sessionId"] = json!(std::process::id());
        record["seq"] = json!(seq);
        record["episode"] = json!(stamp.episode);
        record["simMs"] = json!(stamp.sim_ms);
        seq += 1;
        let mut bytes = serde_json::to_vec(&record)?;
        bytes.push(b'\n');
        file.write_all(&bytes)
    };
    let mut hello = contract();
    let name = match scope {
        Scope::Lifecycle => "lifecycle",
        Scope::Drive => "drive",
    };
    hello["scope"] = json!(name);
    hello["capabilities"] = hello["scopes"][name].clone();
    hello["type"] = json!("hello");
    hello["clock"] = json!(if headless { "fixed" } else { "desktop" });
    if headless {
        hello["tickMs"] = json!(openkart_runtime::TICK_MS);
    }
    write(hello, Default::default())?;
    let _ = ready.send(());
    while let Some((stamp, event)) = events.next_stamped() {
        write(serde_json::to_value(event)?, stamp)?;
    }
    let terminal = events.terminal().map_err(io::Error::other)?;
    let result = result.recv().ok().flatten();
    let outcome = match result.map(|(outcome, _)| outcome) {
        Some(Outcome::Finished) => "finished",
        Some(Outcome::Quit) => "quit",
        Some(Outcome::TickLimit) => "tickLimit",
        None => "error",
    };
    let mut end = serde_json::to_value(terminal)?;
    end["type"] = json!("end");
    end["outcome"] = json!(outcome);
    end["summaryWritten"] = json!(result.is_some_and(|(_, ok)| ok));
    end["observationComplete"] = json!(terminal.observation_reason.is_none());
    write(end, terminal.progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use session::{Event, Observation, Status, Step};

    #[test]
    fn advertised_layout_packs_the_same_raw_step_as_rl() {
        let frame = openkart_runtime::RolloutFrame {
            position: [1., 2., 3.],
            speed_kmh: 4.,
            lap: 5,
            section: 6,
            continuous_distance: 7.,
            slots: [8., 9., 10.],
            gauge_ratio: 0.5,
            booster_state: 11,
            wheel_contact: true,
            crashes: 12,
            phase: 13,
            elapsed_ms: 14.,
            reset_kart_action: true,
            ..Default::default()
        };
        let observation = Observation::project(&frame, [Some([1., 2., 3.]), None, None, None]);
        let status = Status {
            advanced: 1,
            ticks: 2,
            collisions: 3,
            drift_starts: 4,
            terminated: true,
            truncated: false,
            finish_ms: Some(5.),
        };
        let event = serde_json::to_value(Event::Step {
            sim_ms: 10.,
            action_mask: 1,
            step: Step {
                observation,
                status,
            },
        })
        .unwrap();
        let hello = contract();
        assert_eq!(event["actionMask"], 1);
        assert_eq!(event["simMs"], 10.);
        assert_eq!(event["type"], "step");
        for (key, fields) in [
            ("observation", "observationFields"),
            ("status", "statusFields"),
        ] {
            let actual = event[key].as_object().unwrap();
            let names = hello[fields].as_array().unwrap();
            assert_eq!(actual.len(), names.len());
            assert!(names
                .iter()
                .all(|name| actual.contains_key(name.as_str().unwrap())));
        }
        let expected = observation
            .row()
            .into_iter()
            .chain(status.row())
            .collect::<Vec<_>>();
        let mut python =
            std::process::Command::new(if cfg!(windows) { "python" } else { "python3" });
        let output = python
            .arg("-c")
            .arg(concat!(
                "import json,sys\n",
                "sys.path.insert(0,sys.argv[1])\n",
                "from session import raw_row\n",
                "print(json.dumps(list(raw_row(*json.loads(sys.argv[2])))))"
            ))
            .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples"))
            .arg(json!([hello, event]).to_string())
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            serde_json::from_slice::<Vec<f32>>(&output.stdout).unwrap(),
            expected
        );
    }
}
