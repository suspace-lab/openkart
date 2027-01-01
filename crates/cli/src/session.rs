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

#[derive(Clone, Copy, Debug, clap::ValueEnum, PartialEq, Eq)]
pub enum Extra {
    Hud,
    Edges,
    Wheels,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum, PartialEq)]
pub enum Host {
    Desktop,
    Hosted,
}

pub(crate) fn rate(s: &str) -> Result<f64, String> {
    s.parse()
        .ok()
        .filter(|v| (0.1..=8.).contains(v))
        .ok_or_else(|| "expected playback rate in 0.1..8".into())
}

pub(crate) fn size(value: &str) -> Result<[u32; 2], String> {
    let (w, h) = value.split_once('x').ok_or("expected WxH")?;
    let dimension = |s: &str| {
        s.parse()
            .ok()
            .filter(|v| (1..=4096).contains(v))
            .ok_or("expected dimensions in 1..4096")
    };
    Ok([dimension(w)?, dimension(h)?])
}

#[derive(Debug, clap::Args)]
pub struct Channels {
    /// Read-only playback of one local KSV.
    #[arg(long,conflicts_with_all=["showroom","input_v1","headless","record","records","ghost","events_extra","nickname"])]
    pub replay: Option<std::path::PathBuf>,
    /// Hosted kart and character preview. For transparent compositing, check preview.hosted.showroomAlpha in the session schema.
    #[arg(long,requires_all=["kart","character","control_v1","preview_v1"],conflicts_with_all=["input_v1","headless","record","records","ghost","events_extra","nickname"])]
    pub showroom: bool,
    /// Playback position in milliseconds.
    #[arg(long, requires = "replay")]
    pub at_ms: Option<u32>,
    /// Replay camera (default chase).
    #[arg(long, value_enum, requires = "replay")]
    pub view: Option<super::ReplayView>,
    /// Playback speed multiplier from 0.1 to 8.
    #[arg(long,requires="replay",value_parser=rate)]
    pub rate: Option<f64>,
    /// Select the session presentation host.
    #[arg(long, value_enum, default_value = "desktop")]
    host: Host,
    /// Fixed physical extent for hosted sessions.
    #[arg(long,value_parser=size,value_name="WxH", conflicts_with_all=["width","height","windowed","fullscreen","headless","vsync","fps_limit"])]
    render_size: Option<[u32; 2]>,
    /// Hosted rendering rate in frames per second (15 to 360).
    #[arg(long,value_parser=clap::value_parser!(u32).range(15..=360),conflicts_with="fps_limit")]
    render_fps: Option<u32>,
    /// Subscribe independently of drive. Repeat for additional topics.
    #[arg(long, value_enum, requires = "events_v1")]
    events_extra: Vec<Extra>,
    /// Simulation sample rate for a selected hud or wheels topic (1-60).
    #[arg(long, value_name = "TOPIC=N", requires = "events_v1")]
    events_hz: Vec<String>,
    /// Dedicated inherited duplex endpoint for desktop commands.
    #[arg(
        long,
        value_name = "ENDPOINT",
        requires = "events_v1",
        conflicts_with = "headless"
    )]
    control_v1: Option<usize>,
    /// Separate desktop input endpoint. Requires control and events.
    #[arg(
        long,
        value_name = "ENDPOINT",
        requires = "control_v1",
        conflicts_with = "headless"
    )]
    input_v1: Option<usize>,
}
impl Channels {
    pub(super) fn accepts_local_driver(&self) -> bool {
        self.host == Host::Desktop
            && self.input_v1.is_none()
            && !self.showroom
            && self.replay.is_none()
    }

    pub(super) fn topics(&self) -> Result<session::Topics, &'static str> {
        let mut t = session::Topics::default();
        for (i, extra) in self.events_extra.iter().enumerate() {
            if self.events_extra[..i].contains(extra) {
                return Err("duplicate topic");
            }
            match extra {
                Extra::Hud => t.hud = Some(20),
                Extra::Wheels => t.wheels = Some(20),
                Extra::Edges => t.edges = true,
            }
        }
        let mut seen = Vec::new();
        for pair in &self.events_hz {
            let (name, value) = pair.split_once('=').ok_or("expected TOPIC=N")?;
            if seen.contains(&name) {
                return Err("duplicate rate");
            }
            seen.push(name);
            let hz = value
                .parse::<u8>()
                .ok()
                .filter(|v| (1..=60).contains(v))
                .ok_or("invalid rate")?;
            match name {
                "hud" if t.hud.is_some() => t.hud = Some(hz),
                "wheels" if t.wheels.is_some() => t.wheels = Some(hz),
                _ => return Err("unselected or unsupported topic rate"),
            }
        }
        Ok(t)
    }
}

fn topics(scope: Scope, t: session::Topics) -> Value {
    let mut v = Vec::new();
    for (name, hz, max, clock) in [
        ("session", None, None, "lifecycle"),
        ("drive", Some(20), Some(20), "simulation"),
        ("hud", t.hud, Some(60), "simulation"),
        ("edges", None, None, "hostAdvance"),
        ("wheels", t.wheels, Some(60), "simulation"),
    ] {
        if (name == "drive" && matches!(scope, Scope::Lifecycle))
            || (name == "edges" && !t.edges)
            || (max.is_some() && hz.is_none())
        {
            continue;
        }
        v.push(json!({"topic":if name=="session"{"lifecycle"}else{name},"schema":format!("openkart.{name}/1"),"stability":if name=="wheels"{"experimental"}else{"stable"},"timebase":clock,"hz":hz,"maxHz":max}));
    }
    Value::Array(v)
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
           "desktopOnly":false,"hosted":{"ready":"firstRelease","maxDimension":4096,"fps":[15,360],"releaseTimeoutMs":5000},"slots":3,"frameBytes":64,"releaseBytes":24,
           "origin":"topLeft","hud":true,"formats":["bgra8unorm","rgba8unorm"]});
    // A four-channel format alone does not specify the compositing convention.
    preview["hosted"]["showroomAlpha"] = if cfg!(target_os = "macos") {
        json!("premultiplied")
    } else {
        json!("unspecified")
    };
    if cfg!(target_os = "linux") {
        preview["transport"] = json!("unixSeqpacket");
        preview["packetBytes"] = json!(112);
    }
    preview
}

pub(super) fn protocol(name: &str) -> Option<Value> {
    use session::remote::{CONTROL, INPUT, MAX_LINE};
    let mut spec = match name {
        CONTROL => json!({
            "flag":"--control-v1","requires":["--events-v1"],"permission":"raceControl","queueCapacity":32,
            "requestFields":["schema","launchId","id","episode","op"],"responseFields":["id","applied","code","episode","simMs","state","resultsReady","generation"],
            "errorCodes":["invalid","busy","idConflict","expiredId","staleEpisode","resultsNotReady","invalidState"],
            "replayOperations":["heartbeat","pause","resume","exit","leave","seek","setRate","selectRider"],
            "showroomOperations":["heartbeat","exit","leave","orbit","setDisplay"],
            "args":{"seek":["positionMs"],"setRate":["rate"],"selectRider":["rider"],"orbit":["x","y","zoom"],"setDisplay":["kart","character","color?","plateId?","decalId?","uniformId?","petId?","flyingPetId?","balloonId?","headBandId?","goggleId?","handGearLId?","headPhoneId?","auraId?","wrapId?","tailLightId?","exhaustId?","transformPreview?"]},
            "viewerResponseFields":["revision","firstSequence"],"orbit":{"x":[0,1],"y":[0,1],"zoom":[0.5,2]},"rate":[0.1,8],
            "operations":["heartbeat","pause","resume","retry","reset","leave","dismiss","exit"],
            "states":["loading","running","paused","settling","results"],"resultCache":64,"heartbeatMs":250,"timeoutMs":1000,
            "example":{"schema":CONTROL,"launchId":"fromHello","id":1,"episode":0,"op":"pause"}
        }),
        INPUT => json!({
            "flag":"--input-v1","requires":["--events-v1","--control-v1"],"permission":"exclusiveDriving","queueCapacity":256,
            "requestFields":["schema","launchId","episode","inputSeq","focusEpoch","timeMs","event"],
            "eventKinds":{"logicalAction":["logicalAction","down"],"keyCode":["keyCode","down"],"pointer":["x","y","inside","generation","button?","down?"],"focusGained":["heldMask"],"focusLost":[],"releaseAll":[]},
            "logicalActions":["forward","brake","left","right","drift","boost","instantBoost","swap"],"pointerButtons":["left"],"responseFields":["appliedThrough","appliedSimMs","episode","generation","applied","code"],
            "example":{"schema":INPUT,"launchId":"fromHello","episode":0,"inputSeq":1,"focusEpoch":1,"timeMs":0,"event":{"kind":"focusGained","heldMask":0}}
        }),
        "openkart.hud/1" => {
            json!({"fields":["phaseName","countdownStep","countdownStartSimMs","countdownRemainingMs","goSimMs","lap","laps","bestLapMs","gaugeRatio","gaugeFull","smallBoostReady","immediate"],"immediateOn":["phaseName","countdownStep","smallBoostReady"]})
        }
        "openkart.edges/1" => {
            json!({"fields":["inputSource","edgeSeq","gaps","heldMask","edges"],"edgeFields":["edgeSeq","logicalAction","down","clearReason","heldMask"],"maxBatch":32,"queueCapacity":32})
        }
        "openkart.wheels/1" => {
            json!({"fields":["frontLeft","frontRight","rearLeft","rearRight","driftDurationMs","boostRemainingMs"],"wheelFields":["contact","compressionRatio","compressionDelta","deltaTimeMs","compressionRatePerSec","normal","contactPoint","tiltDeg"],"perspective":"driver","space":"world","up":"+Y"})
        }
        _ => return None,
    };
    spec["schema"] = json!(name);
    if matches!(name, CONTROL | INPUT) {
        spec["transport"] =
            json!({"unix":"inheritedUnixStreamPair","windows":"inheritedPrivateMessagePipe"});
        spec["direction"] = json!("duplex");
        spec["encoding"] = json!("jsonl");
        spec["stability"] = json!("experimental");
        spec["desktopOnly"] = json!(false);
        spec["maxLineBytes"] = json!(MAX_LINE);
        spec["maxInteger"] = json!(9007199254740991u64);
        spec["conflictsWith"] = json!(["--headless"]);
        spec["distinctEndpoints"] = json!(true);
    } else {
        let all = topics(
            Scope::Drive,
            session::Topics {
                hud: Some(20),
                wheels: Some(20),
                edges: true,
            },
        );
        let topic = all.as_array()?.iter().find(|v| v["schema"] == name)?;
        spec.as_object_mut()?.extend(topic.as_object()?.clone());
        if name != "openkart.edges/1" {
            spec["minHz"] = json!(1);
            spec["defaultHz"] = json!(20);
        }
        spec["flag"] = json!("--events-extra");
        spec["requires"] = json!(["--events-v1"]);
        spec["direction"] = json!("outbound");
    }
    Some(spec)
}

pub(super) fn contract() -> Value {
    json!({
        "schema": SCHEMA, "driveSchema":session::SCHEMA,
        "transport":"inheritedPipe", "encoding":"jsonl", "flag":"--events-v1",
        "direction":"outbound", "defaultScope":"drive","maxLineBytes":16384,
        "extraTopics":["openkart.hud/1","openkart.edges/1","openkart.wheels/1"],
        "readyFields":["era","speed","mode","laps","recordsPolicy","effectiveRecords","eligibility","host","inputSource","controlUsed","capabilities"],
        "settledFields":["recording","raceMetadata","eligibility","saveAttempted","recordSaved","ghostSaved","newRecord","reasonCode","finishMs","resultsReady","host","inputSource","controlUsed"],
        "finishOrder":["finished","settled","resultsReady"],
        "settlementReasons":["scripted","ineligible","recordsOff","noRecording","saveFailed","ghostFailed","newRecord","notFaster"],
        "scopes":{"lifecycle":["lifecycle"],"drive":["lifecycle","observation","actionMask"]},
        "envelope":["schema","type","sessionId","seq","episode","simMs"],
        "endFields":["outcome","hostCalls","episodeAdvances","observationComplete","observationReason","lifecycleGaps","coalescedSteps","coalescedHud","coalescedWheels","edgeGaps","throttledSamples","resultsReady","summaryWritten"],
        "outcomes":["finished","quit","tickLimit","error"],
        "observationFields":["position","velocity","forward","right","up","speedKmh",
            "lap","section","distance","slots","gauge","boosterState","grounded",
            "wrongWay","finished","drifting","crashes","phase","elapsedMs","resetKart","ahead"],
        "statusFields":["advanced","ticks","collisions","driftStarts","terminated","truncated","finishMs"],
        "recording":["saved","unfinished","noSamples","exists","encodeFailed","writeFailed"],
        "playbackFields":["positionMs","durationMs","rate","rider","paused","revision","speedKmh"],
        "events":["displayReady","playback","hello","ready","started","hud","edges","wheels","settled","resultsReady","step","paused","resumed","retry","reset","finished","previewUnavailable","unavailable","end"],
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
    selected: session::Topics,
    channels: Channels,
    headless: bool,
    launch: impl FnOnce(session::Outputs) -> Result<Receipt, String>,
) -> Result<(), String> {
    let viewer = channels.showroom || channels.replay.is_some();
    let mode = if channels.showroom {
        "showroom"
    } else if viewer {
        "replay"
    } else {
        "race"
    };
    let scope = if viewer { Scope::Lifecycle } else { scope };
    let hosted = match (channels.host, channels.render_size, channels.render_fps) {
        (Host::Desktop, None, None) if !channels.showroom => None,
        (Host::Hosted, Some(size), Some(fps))
            if !headless && pipe.is_some() && preview.is_some()
                && channels.control_v1.is_some() && channels.input_v1.is_some() != viewer =>
        {
            Some((size, fps))
        }
        _ => return Err("hosted requires --render-size, --render-fps, events, preview, control and (live races only) input".into()),
    };
    let endpoints = [
        pipe,
        preview.as_deref().and_then(|p| p.parse().ok()),
        channels.control_v1,
        channels.input_v1,
    ];
    for (i, endpoint) in endpoints.iter().enumerate() {
        if endpoint.is_some_and(|a| endpoints[..i].iter().flatten().any(|b| pipe::same(a, *b))) {
            return Err("session requires separate dedicated endpoints".into());
        }
    }
    let duplex =
        |fd| pipe::duplex(fd).map_err(|_| "expected a dedicated inherited local duplex endpoint");
    let control = channels.control_v1.map(duplex).transpose()?;
    let input = channels.input_v1.map(duplex).transpose()?;
    let preview = preview
        .as_deref()
        .map(session::Preview::connect)
        .transpose()?;
    let Some(pipe) = pipe else {
        return launch(session::Outputs {
            remote: None,
            hosted,
            observer: None,
            preview,
        })
        .and_then(|receipt| receipt.written);
    };
    let file =
        pipe::writer(pipe).map_err(|_| "expected a dedicated inherited writable event pipe")?;
    let launch_id = session::remote::launch_id();
    let remote = control
        .map(|file| session::remote::Remote::connect(file, input, launch_id.clone()))
        .transpose()
        .map_err(|_| "cannot start session channels")?;
    let (observer, recv) = Observer::with_topics(matches!(scope, Scope::Drive), selected);
    let mut hello = contract();
    if let Some((size, fps)) = hosted {
        hello["host"] = json!("hosted");
        hello["renderSize"] = json!(size);
        hello["renderFps"] = json!(fps);
    }
    hello["mode"] = json!(mode);
    hello["launchId"] = json!(launch_id);
    hello["topics"] = topics(scope, selected);
    hello["control"] = json!(channels.control_v1.is_some());
    hello["input"] = json!(channels.input_v1.is_some());
    let (ready_tx, ready_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    thread::Builder::new()
        .name("session-events".into())
        .spawn(move || {
            let _ = publish(file, hello, scope, headless, recv, result_rx, ready_tx);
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
        remote,
        hosted,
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
    mut hello: Value,
    scope: Scope,
    headless: bool,
    mut events: session::Events,
    result: mpsc::Receiver<Option<(Outcome, bool)>>,
    ready: mpsc::Sender<()>,
) -> io::Result<()> {
    let mut seq = 0u64;
    let mut window = std::time::Instant::now();
    let mut optional_bytes = 0;
    let mut throttled = 0u64;
    let mut write = |mut record: Value, stamp: session::Progress| -> io::Result<()> {
        record["schema"] = json!(SCHEMA);
        record["sessionId"] = json!(std::process::id());
        record["seq"] = json!(seq);
        record["episode"] = json!(stamp.episode);
        record["simMs"] = json!(stamp.sim_ms);
        if record["type"] == "end" {
            record["throttledSamples"] = json!(throttled);
        }
        let ordinary =
            record["type"] == "wheels" || (record["type"] == "hud" && record["immediate"] == false);
        let mut bytes = serde_json::to_vec(&record)?;
        bytes.push(b'\n');
        if bytes.len() > 16384 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if ordinary {
            if window.elapsed() >= Duration::from_secs(1) {
                window = std::time::Instant::now();
                optional_bytes = 0;
            }
            if optional_bytes + bytes.len() > 512 * 1024 {
                throttled += 1;
                return Ok(());
            }
            optional_bytes += bytes.len();
        }
        seq += 1;
        file.write_all(&bytes)
    };

    let name = match scope {
        Scope::Lifecycle => "lifecycle",
        Scope::Drive => "drive",
    };
    hello["scope"] = json!(name);
    hello["capabilities"] = hello["scopes"][name].clone();
    hello["type"] = json!("hello");
    hello["clock"] = json!(if headless {
        "fixed"
    } else if hello["host"] == "hosted" {
        "hosted"
    } else {
        "desktop"
    });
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
