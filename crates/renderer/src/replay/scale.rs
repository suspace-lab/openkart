use super::{error, input, Answer};
pub(super) use openkart_replay::scale::{Scale, ScaleEffect};
use serde_json::{json, Value};

pub(super) fn from_wire(event: &Value) -> Result<ScaleEffect, String> {
    match event["kind"].as_str() {
        Some("scale-reset") => Ok(ScaleEffect::Reset),
        Some("flatten") => Ok(ScaleEffect::Flatten(
            event["mode"].as_u64().unwrap_or(0) as u32
        )),
        _ => Ok(ScaleEffect::Grow {
            start: super::remote::array(&event["start"])?,
            percent: event["target"].as_f64().unwrap_or(0.),
        }),
    }
}

fn vector([x, y, z]: [f64; 3]) -> Value {
    json!({ "x": x, "y": y, "z": z })
}

pub(super) fn command(scale: &mut Scale, op: u32, a: &[f64], text: &str) -> Answer {
    let time = a.first().copied().unwrap_or(0.);
    match op {
        0 => scale.receive(from_wire(&input(text)?)?, time),
        1 => scale.flatten_mode(a.get(1).copied().unwrap_or(0.) as u32, time),
        2 => scale.update(time),
        3 => return Ok(vector(scale.visual())),
        4 => {
            let state = scale.snapshot();
            return Ok(json!({
                "bodyScale": state.body,
                "main": vector(state.main),
                "flatten": vector(state.flatten),
                "growth": state.growth.map(|growth| json!({
                    "atMs": growth.at_ms,
                    "start": vector(growth.start),
                    "target": vector(growth.target),
                })),
                "restoreAt": state.restore,
            }));
        }
        _ => return Err(error("Invalid remote scale operation")),
    }
    Ok(Value::Null)
}
