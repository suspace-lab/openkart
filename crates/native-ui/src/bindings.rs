use crate::tree::at;
use serde_json::Value;
use std::sync::Arc;

type BindingResult<T> = Result<T, &'static str>;

#[derive(Clone, Copy, Debug)]
pub struct HudNodes {
    pub speed_text: Option<u32>,
    pub speed_hand: Option<u32>,
    pub mq_gauge: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct HudBinding {
    pub session: BindingResult<u32>,
    pub nodes: BindingResult<HudNodes>,
}

impl HudBinding {
    pub(crate) fn read(wire: &Value) -> Self {
        let session = at(wire, "session");
        let session = if (1. ..=u32::MAX as f64).contains(&session) && session.fract() == 0. {
            Ok(session as u32)
        } else {
            Err("Invalid HUD session binding")
        };
        let optional = |key: &str| {
            let value = &wire[key];
            if value.is_null() {
                return Ok(None);
            }
            value
                .as_f64()
                .filter(|id| (1. ..=u32::MAX as f64).contains(id) && id.fract() == 0.)
                .map(|id| Some(id as u32))
                .ok_or("Invalid HUD node binding")
        };
        let nodes = (|| {
            Ok(HudNodes {
                speed_text: optional("speedText")?,
                speed_hand: optional("speedHand")?,
                mq_gauge: optional("mqGauge")?,
            })
        })();
        Self { session, nodes }
    }
}

#[derive(Clone, Debug)]
pub struct SlotBinding {
    pub owner: BindingResult<(u32, u32)>,
    presentation: BindingResult<Option<Arc<[f64]>>>,
}

impl SlotBinding {
    pub(crate) fn read(wire: &Value) -> Self {
        let widget = at(wire, "widget");
        let session = at(wire, "session");
        let owner = if widget < 1. || session < 1. || widget.fract() != 0. || session.fract() != 0.
        {
            Err("Invalid slot binding")
        } else {
            Ok((widget as u32, session as u32))
        };
        let presentation = match &wire["presentation"] {
            Value::Null => Ok(None),
            Value::Array(values) => values
                .iter()
                .map(|value| {
                    value
                        .as_f64()
                        .filter(|number| number.is_finite())
                        .ok_or("Invalid slot presentation value")
                })
                .collect::<BindingResult<Arc<[f64]>>>()
                .map(Some),
            _ => Err("Invalid slot presentation"),
        };
        Self {
            owner,
            presentation,
        }
    }

    pub fn presentation(&self) -> BindingResult<Option<&[f64]>> {
        self.presentation
            .as_ref()
            .map(|value| value.as_deref())
            .map_err(|error| *error)
    }
}
