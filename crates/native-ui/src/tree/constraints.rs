use super::{at, number, text, yes};
use serde_json::{Number, Value};

#[derive(Clone, Debug)]
pub(crate) struct Popover {
    pub target: u32,
    pub gap: f64,
    pub prefer_right: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Tooltip {
    pub point: [f64; 2],
    pub offset: [f64; 2],
    pub above: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AnchorEdge {
    Above,
    Below,
    Gutter,
}

#[derive(Clone, Debug)]
pub(crate) struct Anchor {
    pub target: u32,
    pub edge: AnchorEdge,
}

#[derive(Clone, Debug)]
pub(crate) struct CommandItem {
    pub id: u32,
    pub authored_id: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct CommandRow {
    pub items: Vec<CommandItem>,
    pub positions: Vec<Vec<Option<f64>>>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LayoutConstraint {
    pub fill: bool,
    pub position: Option<[f64; 2]>,
    pub offset: Option<[f64; 2]>,
    pub center_on_authored_rect_y: bool,
    pub popover: Option<Popover>,
    pub tooltip: Option<Tooltip>,
    pub anchor: Option<Anchor>,
    pub row: Option<CommandRow>,
    choice_position_shape: Option<[Option<Number>; 2]>,
}

impl LayoutConstraint {
    pub(super) fn from_wire(value: &Value) -> Self {
        let coords = |value: &Value| [at(value, "x"), at(value, "y")];
        let optional = |value: &Value| (!value.is_null()).then(|| coords(value));
        let popover = &value["popover"];
        let tooltip = &value["tooltip"];
        let anchor = &value["target"];
        let obj = value.as_object();
        let shape = obj.filter(|fields| fields.len() == 1).and_then(|fields| {
            let p = fields.get("position")?.as_object()?;
            if p.len() != 2 {
                return None;
            }
            let word = |key| {
                let component = p.get(key)?;
                if component.is_null() {
                    Some(None)
                } else {
                    component.as_number().cloned().map(Some)
                }
            };
            Some([word("x")?, word("y")?])
        });
        Self {
            fill: yes(&value["fill"]),
            position: optional(&value["position"]),
            offset: optional(&value["offset"]),
            center_on_authored_rect_y: yes(&value["centerOnAuthoredRectY"]),
            popover: (!popover.is_null()).then(|| Popover {
                target: at(popover, "target") as u32,
                gap: at(popover, "gap"),
                prefer_right: text(&popover["side"]) == "right",
            }),
            tooltip: (!tooltip.is_null()).then(|| Tooltip {
                point: coords(&tooltip["point"]),
                offset: coords(&tooltip["offset"]),
                above: tooltip["above"] != false,
            }),
            anchor: (!anchor.is_null()).then(|| Anchor {
                target: number(anchor) as u32,
                edge: match text(&value["edge"]) {
                    "above" => AnchorEdge::Above,
                    "gutter" => AnchorEdge::Gutter,
                    _ => AnchorEdge::Below,
                },
            }),
            row: value["commandRow"].as_array().map(|items| CommandRow {
                items: items
                    .iter()
                    .map(|id| {
                        let authored_id = number(id);
                        CommandItem {
                            id: authored_id as u32,
                            authored_id,
                        }
                    })
                    .collect(),
                positions: value["positions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|row| {
                        row.as_array()
                            .into_iter()
                            .flatten()
                            .map(|position| (!position.is_null()).then(|| number(position)))
                            .collect()
                    })
                    .collect(),
            }),
            choice_position_shape: shape,
        }
    }

    pub(crate) fn place_choice(&mut self, position: [f64; 2]) -> bool {
        let shape = position.map(Number::from_f64);
        let position =
            std::array::from_fn(|i| shape[i].as_ref().and_then(Number::as_f64).unwrap_or(0.));
        let changed = self.choice_position_shape.as_ref() != Some(&shape);
        *self = Self {
            position: Some(position),
            choice_position_shape: Some(shape),
            ..Self::default()
        };
        changed
    }
}
