use super::{at, number, text, yes};
use serde_json::Value;

#[derive(Clone)]
pub(crate) struct LayoutDefaults {
    pub taskbar: TaskbarDefaults,
    pub track_card: TrackCardDefaults,
    pub choice: ChoiceDefaults,
    pub tab_text_padding: f64,
    pub tooltip: TooltipDefaults,
    pub combo_box: ComboDefaults,
    pub caption: CaptionDefaults,
    pub button_text: Option<ButtonTextDefaults>,
}

#[derive(Clone)]
pub(crate) struct TaskbarDefaults {
    pub separator_height: f64,
    pub gap: f64,
}

#[derive(Clone)]
pub(crate) struct TrackCardDefaults {
    pub extra_height: f64,
    pub extra_width: f64,
    pub left: f64,
    pub top: f64,
    pub label_x: f64,
    pub label_y: f64,
    pub dot_x: f64,
    pub dot_height: f64,
    pub dot_extent: f64,
    pub center: f64,
}

#[derive(Clone)]
pub(crate) struct ChoiceDefaults {
    pub list_length: f64,
    pub scroll_width: f64,
    pub center_visible_items: bool,
    pub margin_x: f64,
}

#[derive(Clone)]
pub(crate) struct TooltipDefaults {
    pub upper_seam: f64,
    pub lower_offset: f64,
}

#[derive(Clone)]
pub(crate) struct ComboDefaults {
    pub frame: String,
    pub width: f64,
    pub edge_inset: f64,
    pub default_height: f64,
}

#[derive(Clone)]
pub(crate) struct CaptionDefaults {
    pub band_insets: Option<[f64; 2]>,
    pub frames: Vec<Option<String>>,
    pub offset: [f64; 2],
    pub align_attribute: String,
    pub label_offset_y: f64,
    pub label_height: f64,
}

#[derive(Clone)]
pub(crate) struct ButtonTextDefaults {
    pub tab_active: Option<String>,
    pub tab_hover: Option<String>,
    pub colors: [Option<String>; 4],
}

impl LayoutDefaults {
    pub(crate) fn from_wire(wire: &Value) -> Self {
        let taskbar = &wire["taskbar"];
        let track = &wire["trackCard"];
        let choice = &wire["choice"];
        let preview = &wire["preview"];
        let tooltip = &preview["tooltip"];
        let combo = &preview["comboBox"];
        let caption = &wire["caption"];
        let label = &caption["label"];
        let button = &wire["buttonText"];
        Self {
            taskbar: TaskbarDefaults {
                separator_height: at(taskbar, "separatorHeight"),
                gap: at(taskbar, "gap"),
            },
            track_card: TrackCardDefaults {
                extra_height: at(track, "extraHeight"),
                extra_width: at(track, "extraWidth"),
                left: at(track, "left"),
                top: at(track, "top"),
                label_x: at(track, "labelX"),
                label_y: at(track, "labelY"),
                dot_x: at(track, "dotX"),
                dot_height: at(track, "dotHeight"),
                dot_extent: at(track, "dotExtent"),
                center: at(track, "center"),
            },
            choice: ChoiceDefaults {
                list_length: at(choice, "defaultListLength"),
                scroll_width: at(choice, "scrollWidth"),
                center_visible_items: yes(&choice["centerVisibleItems"]),
                margin_x: number(&choice["margin"][0]),
            },
            tab_text_padding: at(preview, "tabTextPadding"),
            tooltip: TooltipDefaults {
                upper_seam: at(tooltip, "upperSeam"),
                lower_offset: at(tooltip, "lowerOffset"),
            },
            combo_box: ComboDefaults {
                frame: text(&combo["frame"]).into(),
                width: at(combo, "width"),
                edge_inset: at(combo, "edgeInset"),
                default_height: at(combo, "defaultHeight"),
            },
            caption: CaptionDefaults {
                band_insets: caption["bandInsets"].is_array().then(|| {
                    [
                        number(&caption["bandInsets"][0]),
                        number(&caption["bandInsets"][1]),
                    ]
                }),
                frames: caption["frames"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|frame| frame.as_str().map(str::to_owned))
                    .collect(),
                offset: [at(&caption["offset"], "x"), at(&caption["offset"], "y")],
                align_attribute: text(&label["alignAttribute"]).into(),
                label_offset_y: at(label, "offsetY"),
                label_height: at(label, "height"),
            },
            button_text: (!button.is_null()).then(|| ButtonTextDefaults {
                tab_active: button["tabActive"].as_str().map(str::to_owned),
                tab_hover: button["tabHover"].as_str().map(str::to_owned),
                colors: std::array::from_fn(|state| {
                    button["colors"][state].as_str().map(str::to_owned)
                }),
            }),
        }
    }
}
