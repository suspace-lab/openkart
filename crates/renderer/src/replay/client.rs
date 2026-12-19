use super::peer::{enc, jmax, num, round_half_up};
use super::{error, input, Answer};
use serde::Serialize;
use serde_json::{json, value::RawValue, Number, Value};
use std::collections::BTreeMap;
fn min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a == 0. && b == 0. {
        if a.is_sign_negative() || b.is_sign_negative() {
            -0.
        } else {
            0.
        }
    } else {
        a.min(b)
    }
}
fn age(now: f64, at: f64) -> Value {
    let rounded = round_half_up(now - at);
    enc(min(4294967295., jmax(0., rounded)))
}
#[derive(Clone)]
struct Request {
    category: String,
    sent: bool,
    deadline: f64,
}

#[derive(Serialize)]
#[serde(untagged)]
enum ClientField {
    Empty,
    Flag(bool),
    Text(String),
    Numeric(Number),
    Nonfinite {
        #[serde(rename = "$number")]
        tag: &'static str,
    },
    Failure(RequestFailure),
    Extension(ExtensionField),
}

#[derive(Serialize)]
struct RequestFailure {
    #[serde(rename = "type")]
    request: String,
    detail: String,
    at: Number,
}

impl RequestFailure {
    fn read(value: &Value) -> Option<Self> {
        (value.as_object()?.len() == 3).then_some(())?;
        Some(Self {
            request: value["type"].as_str()?.to_owned(),
            detail: value["detail"].as_str()?.to_owned(),
            at: value["at"].as_number()?.clone(),
        })
    }
}

#[derive(Serialize)]
#[serde(transparent)]
struct ExtensionField {
    wire: Box<RawValue>,
    #[serde(skip)]
    number: f64,
}

impl ClientField {
    fn read(key: &str, value: &Value) -> Self {
        if key == "lastRequestFailure" {
            if let Some(failure) = RequestFailure::read(value) {
                return Self::Failure(failure);
            }
        }
        match value {
            Value::Null => Self::Empty,
            Value::Bool(flag) => Self::Flag(*flag),
            Value::String(text) => Self::Text(text.clone()),
            Value::Number(number) => Self::Numeric(number.clone()),
            _ => Self::Extension(ExtensionField {
                wire: RawValue::from_string(value.to_string())
                    .expect("serialized control policy field"),
                number: num(value),
            }),
        }
    }

    fn encoded(value: f64) -> Self {
        if let Some(word) = Number::from_f64(value) {
            Self::Numeric(word)
        } else {
            let tag = if value.is_nan() {
                "NaN"
            } else if value > 0. {
                "Infinity"
            } else {
                "-Infinity"
            };
            Self::Nonfinite { tag }
        }
    }

    fn number(&self) -> f64 {
        match self {
            Self::Numeric(word) => word.as_f64().unwrap_or(f64::NAN),
            Self::Nonfinite { tag: "Infinity" } => f64::INFINITY,
            Self::Nonfinite { tag: "-Infinity" } => f64::NEG_INFINITY,
            Self::Extension(field) => field.number,
            _ => f64::NAN,
        }
    }
}

pub(super) struct Client {
    fields: BTreeMap<String, ClientField>,
    pending: BTreeMap<String, Request>,
    queue: Vec<String>,
    flush_count: f64,
    next_delay: f64,
}
impl Client {
    pub(super) fn new(text: &str) -> Result<Self, String> {
        let mut fields = BTreeMap::from([
            ("nextId".into(), ClientField::encoded(0.)),
            ("lastReplyAt".into(), ClientField::encoded(0.)),
            ("heartbeatFailures".into(), ClientField::encoded(0.)),
            (
                "heartbeatDetail".into(),
                ClientField::Text("request-error".into()),
            ),
            ("lastControlReceivedAt".into(), ClientField::Empty),
            ("lastRequestSentAt".into(), ClientField::Empty),
            ("lastRequestFailure".into(), ClientField::Empty),
        ]);
        if !text.is_empty() {
            let previous = input(text)?;
            if let Some(previous) = previous["fields"].as_object() {
                for (key, value) in previous {
                    fields.insert(key.clone(), ClientField::read(key, value));
                }
            }
        }
        Ok(Self {
            fields,
            pending: BTreeMap::new(),
            queue: Vec::new(),
            flush_count: 0.,
            next_delay: f64::INFINITY,
        })
    }
    fn state(&self) -> Value {
        json!({"fields":self.fields,"queue":self.queue})
    }
    fn number(&self, key: &str) -> f64 {
        self.fields.get(key).map_or(f64::NAN, ClientField::number)
    }
    pub(super) fn command(&mut self, _op: u32, a: &[f64], text: &str) -> Answer {
        let v = input(text)?;
        let op = v["operation"].as_str().unwrap_or("");
        let first = a.first().copied().unwrap_or(f64::NAN);
        let second = a.get(1).copied().unwrap_or(f64::NAN);
        let id = v["id"].as_str().unwrap_or("");
        let category = v["category"].as_str().unwrap_or("");
        let answer = match op {
            "state" => Value::Null,
            "bootstrap-probes" => json!([null, null, null]),
            "recipient-mask" => {
                let mut mask = 0u32;
                for slot in v["slots"].as_array().into_iter().flatten() {
                    mask |= 1u32.wrapping_shl(
                        openkart_simulation::app_runtime::number_word(num(slot)) & 31,
                    );
                }
                json!(mask as i32)
            }
            "send-mask" => {
                let requested = second;
                if !requested.is_finite()
                    || requested.fract() != 0.
                    || !(0. ..=255.).contains(&requested)
                {
                    json!(0)
                } else {
                    json!(
                        (openkart_simulation::app_runtime::number_word(first)
                            & openkart_simulation::app_runtime::number_word(requested))
                            as i32
                    )
                }
            }
            "motion-buffer" => json!(!(first > 8192.)),

            "set" => {
                let key = v["key"]
                    .as_str()
                    .ok_or_else(|| error("Invalid control policy field"))?;
                let value = if v["numeric"] == true {
                    ClientField::encoded(first)
                } else {
                    ClientField::read(key, &v["value"])
                };
                self.fields.insert(key.to_owned(), value);
                Value::Null
            }
            "increment" => {
                let key = v["key"].as_str().unwrap_or("");
                self.fields
                    .insert(key.to_owned(), ClientField::encoded(self.number(key) + 1.));
                Value::Null
            }
            "next" => {
                let value = ClientField::encoded(self.number("nextId") + 1.);
                let answer = json!(value);
                self.fields.insert("nextId".into(), value);
                answer
            }
            "category" => json!(match v["type"].as_str().unwrap_or("") {
                "clock" | "latency-reply" => "maintenance",
                "team-charge" | "giant-state" | "p872-item" | "race-effect" => "race",
                "p2p-signal" | "p2p-relay" => "signaling",
                _ => "operation",
            }),
            "pending-add" => {
                if let Some(r) = self.pending.get_mut(id) {
                    r.category = category.to_owned();
                    r.sent = v["sent"] == true;
                    r.deadline = first;
                } else {
                    self.pending.insert(
                        id.to_owned(),
                        Request {
                            category: category.to_owned(),
                            sent: v["sent"] == true,
                            deadline: first,
                        },
                    );
                }
                Value::Null
            }
            "pending-remove" => {
                self.pending.remove(id);
                Value::Null
            }
            "pending-clear" => {
                self.pending.clear();
                Value::Null
            }
            "mark-sent" => {
                if let Some(r) = self.pending.get_mut(id) {
                    r.sent = true;
                }
                Value::Null
            }
            "enqueue" => {
                self.queue.push(id.to_owned());
                Value::Null
            }
            "queue-clear" => {
                self.queue.clear();
                Value::Null
            }
            "remove-queued" => {
                if let Some(index) = self.queue.iter().position(|v| v == id) {
                    self.queue.remove(index);
                }
                Value::Null
            }
            "queue-order" => {
                let maintenance = |id: &String| {
                    self.pending
                        .get(id)
                        .is_some_and(|r| r.category == "maintenance")
                };
                json!(self
                    .queue
                    .iter()
                    .filter(|id| maintenance(id))
                    .chain(self.queue.iter().filter(|id| !maintenance(id)))
                    .collect::<Vec<_>>())
            }
            "admit" => {
                let maintenance = self
                    .pending
                    .values()
                    .filter(|r| r.category == "maintenance")
                    .count();
                let recent = v["recent"] == true;
                let limit = 28.
                    + if recent {
                        super::control::race_pending_budget(30000.)
                    } else {
                        0.
                    };
                let busy = if category == "maintenance" {
                    maintenance >= 4
                } else {
                    (self.pending.len() - maintenance) as f64 >= limit
                };
                json!(!(busy || (first > 65536. && !recent)))
            }
            "deadline" => enc(first + 30000.),
            "timeout" => {
                let deadline = self.pending.get(id).map(|r| r.deadline).unwrap_or(f64::NAN);
                let remaining = min(deadline, self.number("lastReplyAt") + 30000.) - first;
                json!({"extend":remaining>0.,"delay":enc(min(1000.,remaining))})
            }
            "expired" => json!(self.pending.get(id).is_some_and(|r| first >= r.deadline)),
            "heartbeat-remaining" => {
                let remaining = 30000. - (first - self.number("lastReplyAt"));
                json!({"failed":remaining<=0.,"delay":enc(remaining)})
            }
            "heartbeat-clock" => json!(
                ["timeout", "busy"].contains(&v["code"].as_str().unwrap_or(""))
                    && self.number("heartbeatFailures") >= 2.
            ),
            "heartbeat-close" => {
                let code = v["code"].as_str().unwrap_or("");
                json!(
                    !["timeout", "busy"].contains(&code)
                        || (self.number("heartbeatFailures") >= 2.
                            && first - self.number("lastReplyAt")
                                >= if v["recent"] == true { 30000. } else { 20000. })
                )
            }
            "disconnect-fresh" => {
                json!(first - second < 30000. && first - self.number("lastReplyAt") < 30000.)
            }
            "recent-motion" => json!(
                v["racing"] == true
                    && v["mask"] == true
                    && v["received"] == true
                    && v["sent"] == true
                    && first - second < 2000.
                    && first - a.get(2).copied().unwrap_or(f64::NAN) < 2000.
            ),
            "age" => {
                if v["present"] == true {
                    age(first, second)
                } else {
                    Value::Null
                }
            }
            "reply-age" => enc(jmax(0., round_half_up(first - self.number("lastReplyAt")))),
            "flush-start" => {
                self.flush_count = self
                    .pending
                    .values()
                    .filter(|r| r.sent && r.category != "maintenance")
                    .count() as f64;
                self.next_delay = f64::INFINITY;
                Value::Null
            }
            "flush-gate" => {
                let blocked =
                    first > 65536. || (category != "maintenance" && self.flush_count >= 28.);
                if blocked {
                    self.next_delay = 100.;
                }
                json!(blocked)
            }
            "flush-wait" => {
                if first > 0. {
                    self.next_delay = min(self.next_delay, first);
                    json!(if category != "maintenance" {
                        "break"
                    } else {
                        "continue"
                    })
                } else {
                    json!("ready")
                }
            }
            "flush-sent" => {
                self.flush_count += 1.;
                Value::Null
            }
            "flush-delay" => enc(if self.next_delay.is_finite() {
                jmax(1., self.next_delay)
            } else {
                1.
            }),
            "delay" => json!(match v["name"].as_str().unwrap_or("") {
                "heartbeat" => 15000.,
                "connect" => 20000.,
                "ice-refresh" => 1800000.,
                "ice-fetch" => 3000.,
                "send-window" => 1000.,
                _ => 10000.,
            }),
            "debug" => {
                json!({"pending":self.pending.iter().map(|(id,r)|json!({"id":id,"category":r.category,"sent":r.sent,"deadline":enc(r.deadline)})).collect::<Vec<_>>(),"queue":self.queue,"flushCount":enc(self.flush_count),"nextDelay":enc(self.next_delay)})
            }
            _ => return Err(error("Invalid client control policy operation")),
        };
        Ok(json!({"state":self.state(),"answer":answer}))
    }
}
// Optimization note (control-policy-callback-batches): request handles/promises stay at
// host I/O; numeric admission, order, deadlines and heartbeat/queue state are
// resident. Dirty typed observations/direct budget binding could avoid JSON;
// gains NOT_MEASURED. Prove callback reentrancy/send/timeout/close ordering,
// queue release, overload and CPU/full-frame GPU A/B before batching phases.
