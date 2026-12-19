use super::PeerFieldValue;
use serde_json::Value;

pub(super) enum Connection {
    Disconnected,
    Closed,
    Other,
}

impl Connection {
    fn read(value: &Value) -> Self {
        match value.as_str() {
            Some("disconnected") => Self::Disconnected,
            Some("failed" | "closed") => Self::Closed,
            _ => Self::Other,
        }
    }
}

pub(super) enum ControlMessage {
    Ping { at: f64 },
    Pong { at: f64 },
    MotionAck { sequence: f64 },
    Other,
}

impl ControlMessage {
    fn read(value: &Value, at: f64, sequence: f64) -> Self {
        let codes: Vec<u16> = value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_u64().map(|code| code as u16))
            .collect();
        match String::from_utf16_lossy(&codes).as_str() {
            "ping" => Self::Ping { at },
            "pong" => Self::Pong { at },
            "motion-ack" => Self::MotionAck { sequence },
            _ => Self::Other,
        }
    }
}

pub(super) enum PeerCommand<'a> {
    Create,
    Set {
        key: Option<&'a str>,
        field: PeerFieldValue<'a>,
    },
    Increment(&'a str),
    Snapshot,
    Remove,
    ForcePre {
        reason: &'a str,
        notify: bool,
    },
    ForceFinish {
        reason: &'a str,
        time: Option<f64>,
    },
    Request {
        room: bool,
    },
    EvaluatePre {
        open: bool,
        connection: Connection,
        motion_buffer: f64,
        control_buffer: f64,
    },
    EvaluateFinish {
        relay: Option<f64>,
    },
    Route {
        open: bool,
    },
    SendPlan {
        open: bool,
        buffered: f64,
    },
    Sent {
        probe: bool,
        sequence: f64,
    },
    SendError,
    MaskPeer {
        relay: bool,
        slot: f64,
    },
    Token,
    Sequence,
    Ack,
    ControlOpen {
        open: bool,
    },
    Control(ControlMessage),
    StatsDue {
        open: bool,
    },
    Repair {
        authority: bool,
        pending: bool,
        connection: Connection,
        open: bool,
        channel_closed: bool,
    },
    Latency {
        direct: bool,
    },
    StatsRtt,
    Diagnostics,
    Unknown,
}

impl<'a> PeerCommand<'a> {
    pub(super) fn read(operation: &str, value: &'a Value, words: &[f64], time: f64) -> Self {
        let flag = |key: &str| value[key] == true;
        let text = |key: &str| value[key].as_str().unwrap_or("");
        let word = |index: usize, default| words.get(index).copied().unwrap_or(default);
        let open = || flag("open");
        match operation {
            "create" => Self::Create,
            "set" => Self::Set {
                key: value["key"].as_str(),
                field: PeerFieldValue::read(&value["value"], flag("numeric").then_some(time)),
            },
            "increment" => Self::Increment(text("key")),
            "snapshot" => Self::Snapshot,
            "remove" => Self::Remove,
            "force0" => Self::ForcePre {
                reason: text("reason"),
                notify: flag("notify"),
            },
            "force1" => Self::ForceFinish {
                reason: text("reason"),
                time: flag("clock").then_some(time),
            },
            "request" => Self::Request { room: flag("room") },
            "evaluate0" => Self::EvaluatePre {
                open: open(),
                connection: Connection::read(&value["connection"]),
                motion_buffer: word(1, 0.),
                control_buffer: word(2, 0.),
            },
            "evaluate1" => Self::EvaluateFinish {
                relay: flag("relay").then(|| word(1, f64::NAN)),
            },
            "route" => Self::Route { open: open() },
            "send-plan" => Self::SendPlan {
                open: open(),
                buffered: word(1, 0.),
            },
            "sent" => Self::Sent {
                probe: flag("probe"),
                sequence: word(1, 0.),
            },
            "send-error" => Self::SendError,
            "mask-peer" => Self::MaskPeer {
                relay: flag("relay"),
                slot: word(1, 0.),
            },
            "token" => Self::Token,
            "sequence" => Self::Sequence,
            "ack" => Self::Ack,
            "control-open" => Self::ControlOpen { open: open() },
            "control1" => Self::Control(ControlMessage::read(
                &value["kind"],
                word(1, f64::NAN),
                word(2, f64::NAN),
            )),
            "stats-due" => Self::StatsDue { open: open() },
            "repair" => Self::Repair {
                authority: flag("authority"),
                pending: flag("pending"),
                connection: Connection::read(&value["connection"]),
                open: open(),
                channel_closed: flag("motionClosed") || flag("controlClosed"),
            },
            "latency" => Self::Latency {
                direct: flag("direct"),
            },
            "stats-rtt" => Self::StatsRtt,
            "diagnostics" => Self::Diagnostics,
            _ => Self::Unknown,
        }
    }
}
