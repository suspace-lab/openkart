use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum WorldMode {
    DirectD16Resolve,
    DirectD32,
    OffscreenCopy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldDraw {
    pub mode: WorldMode,
    pub direct: bool,
    pub depth16: bool,
    pub depth_resolve: bool,
    pub split_outlines: bool,
}

impl WorldDraw {
    pub(super) fn plan(
        depth16: bool,
        split_outlines: bool,
        direct_outlines: bool,
        can_resolve_d16: bool,
    ) -> Self {
        let mode = if depth16 {
            if can_resolve_d16 && !split_outlines {
                WorldMode::DirectD16Resolve
            } else {
                WorldMode::OffscreenCopy
            }
        } else if !split_outlines || direct_outlines {
            WorldMode::DirectD32
        } else {
            WorldMode::OffscreenCopy
        };
        Self {
            mode,
            direct: mode != WorldMode::OffscreenCopy,
            depth16,
            depth_resolve: mode == WorldMode::DirectD16Resolve,
            split_outlines,
        }
    }
}
