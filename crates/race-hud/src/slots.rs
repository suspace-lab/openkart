//! Top-left nitro/item slot geometry ported from the modern gameplay commands
//! and the classic native slot widget.

use crate::display::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockArt {
    Freeze,
    Pumpkin,
    Talisman,
}

impl LockArt {
    pub(crate) const ALL: [Self; 3] = [Self::Freeze, Self::Pumpkin, Self::Talisman];

    pub(crate) fn asset(self) -> &'static str {
        match self {
            Self::Freeze => "freeze_slot",
            Self::Pumpkin => "pumpkin_slot",
            Self::Talisman => "talisman_slot",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotLockOverlay {
    pub art: LockArt,
    pub covered: [bool; 3],
    pub opacity: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SlotSpec {
    pub rect: Rect,
    pub uv_pixels: Rect,
    pub adjust: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SlotDefinitions {
    /// Front/current booster slot (`type="2"`).
    pub current: SlotSpec,
    /// Reserve booster slots (`type="1"`).
    pub reserve: SlotSpec,
}

impl SlotDefinitions {
    /// Values authored by the modern item slot template (`item/slot`).
    pub const fn modern() -> Self {
        Self {
            current: SlotSpec {
                rect: Rect::new(0.0, 0.0, 92.0, 92.0),
                uv_pixels: Rect::from_edges(72.0, 0.0, 164.0, 92.0),
                adjust: 4.0,
            },
            reserve: SlotSpec {
                rect: Rect::new(0.0, 0.0, 72.0, 72.0),
                uv_pixels: Rect::from_edges(0.0, 0.0, 72.0, 72.0),
                adjust: 4.0,
            },
        }
    }

    /// Values used by the classic native slot control (`slot.png` atlas).
    pub const fn classic() -> Self {
        Self {
            current: SlotSpec {
                rect: Rect::new(0.0, 0.0, 72.0, 72.0),
                uv_pixels: Rect::from_edges(56.0, 0.0, 128.0, 72.0),
                adjust: 4.0,
            },
            reserve: SlotSpec {
                rect: Rect::new(0.0, 0.0, 56.0, 56.0),
                uv_pixels: Rect::from_edges(0.0, 0.0, 56.0, 56.0),
                adjust: 4.0,
            },
        }
    }
}

pub fn offset_rect(rect: Rect, x: f64, y: f64) -> Rect {
    rounded_edges(rect, x, y, x, y)
}

// PARITY-LOCK(slot): the authored panels round individual edges, never sizes.
fn rounded_edges(r: Rect, l: f64, t: f64, right: f64, bottom: f64) -> Rect {
    let f = |x: f64| x as f32 as f64;
    Rect::from_edges(
        f(r.x + l),
        f(r.y + t),
        f(r.x + r.width + right),
        f(r.y + r.height + bottom),
    )
}

pub fn expand_rect(rect: Rect, amount: f64) -> Rect {
    rounded_edges(rect, -amount, -amount, amount, amount)
}

/// Port of `gameplaySlotRect`: modern monocoque slots are stacked at the
/// top-left with an 82px stride starting at (24, 24).
pub fn gameplay_slot_rect(defs: SlotDefinitions, index: usize, count: usize) -> Rect {
    let slot = if index == 0 {
        defs.current
    } else {
        defs.reserve
    };
    offset_rect(
        slot.rect,
        24.0 + (count.saturating_sub(index).saturating_sub(1)) as f64 * 82.0,
        24.0,
    )
}

/// Port of `gameplayItemRect`: the icon is inset from the frame by `adjust`.
pub fn gameplay_item_rect(defs: SlotDefinitions, index: usize, count: usize) -> Rect {
    let slot = if index == 0 {
        defs.current
    } else {
        defs.reserve
    };
    expand_rect(gameplay_slot_rect(defs, index, count), -slot.adjust)
}

/// Port of the classic native slot control layout (`rect(count, logical)`).
pub fn classic_slot_rect(defs: SlotDefinitions, index: usize, count: usize) -> Rect {
    let slot = if index == 0 {
        defs.current
    } else {
        defs.reserve
    };
    let logical = index;
    let size = slot.rect.width;
    let left = (count as f64 - logical as f64 - 1.0) * 64.0 + 30.0;
    Rect::new(left, 10.0, size, size)
}

pub fn classic_item_rect(defs: SlotDefinitions, index: usize, count: usize) -> Rect {
    let slot = if index == 0 {
        defs.current
    } else {
        defs.reserve
    };
    let frame = classic_slot_rect(defs, index, count);
    let icon = frame.width - slot.adjust;
    Rect::new(frame.x + slot.adjust, frame.y + slot.adjust, icon, icon)
}

pub fn slot_reorder_curve(value: f64) -> f64 {
    1.0 - (1.0 - value).powi(3)
}

pub fn interpolate_rect(from: Rect, to: Rect, fraction: f64) -> Rect {
    let value = |a: f64, b: f64| (a + (b - a) * fraction) as f32 as f64;
    Rect::from_edges(
        value(from.x, to.x),
        value(from.y, to.y),
        value(from.x + from.width, to.x + to.width),
        value(from.y + from.height, to.y + to.height),
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotLayout {
    pub frame: Rect,
    pub icon: Rect,
    pub uv_pixels: Rect,
}

/// Lays out every visible slot for the given style.
pub fn slot_layouts(
    style: SlotStyle,
    count: usize,
    reorder_progress: Option<f64>,
) -> Vec<SlotLayout> {
    slot_layouts_with(style, style.definitions(), count, reorder_progress)
}
pub fn slot_layouts_with(
    style: SlotStyle,
    defs: SlotDefinitions,
    count: usize,
    reorder_progress: Option<f64>,
) -> Vec<SlotLayout> {
    (0..count)
        .map(|index| {
            let slot = if index == 0 {
                defs.current
            } else {
                defs.reserve
            };
            let frame = match style {
                SlotStyle::Modern => gameplay_slot_rect(defs, index, count),
                SlotStyle::Classic => classic_slot_rect(defs, index, count),
            };
            let mut icon = match style {
                SlotStyle::Modern => gameplay_item_rect(defs, index, count),
                SlotStyle::Classic => classic_item_rect(defs, index, count),
            };
            if let Some(progress) = reorder_progress.filter(|_| count == 2) {
                let other = match style {
                    SlotStyle::Modern => gameplay_item_rect(defs, 1 - index, count),
                    SlotStyle::Classic => classic_item_rect(defs, 1 - index, count),
                };
                icon = interpolate_rect(other, icon, slot_reorder_curve(progress.clamp(0.0, 1.0)));
            }
            SlotLayout {
                frame,
                icon,
                uv_pixels: slot.uv_pixels,
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotStyle {
    Classic,
    Modern,
}

impl SlotStyle {
    pub const fn from_modern_layout(modern: bool) -> Self {
        if modern {
            Self::Modern
        } else {
            Self::Classic
        }
    }

    pub const fn definitions(self) -> SlotDefinitions {
        match self {
            Self::Classic => SlotDefinitions::classic(),
            Self::Modern => SlotDefinitions::modern(),
        }
    }
}

/// Blink state for disabled slots (authored 100 ms alternating window).
pub fn disabled_blink_highlight(time_ms: f64, window_start_ms: f64) -> bool {
    if !time_ms.is_finite() || !window_start_ms.is_finite() || window_start_ms < 0.0 {
        return false;
    }
    ((time_ms - window_start_ms).floor() as i64 / 100) % 2 == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotIcon {
    None,
    Item(i32),
}

/// Disabled keys are negative. Zero is a valid cloud, so use the only
/// remaining key outside the signed range of positive item IDs for its pair.
pub(crate) fn disabled_key(id: i32) -> i32 {
    if id == 0 {
        i32::MIN
    } else {
        -id
    }
}

/// Resolves the texture token id for a slot's item and disabled state.
pub fn slot_icon_asset(item: f64, disabled: bool, blink_highlight: bool) -> SlotIcon {
    if !(0.0..=f64::from(i32::MAX)).contains(&item) || item.fract() != 0.0 {
        return SlotIcon::None;
    }
    let id = item as i32;
    if !disabled {
        return SlotIcon::Item(id);
    }
    // Disabled slots alternate between the normal booster icon and the
    // crossed/team face, then settle on the disabled variant.
    if blink_highlight {
        match id {
            6 => SlotIcon::Item(14),
            14 => SlotIcon::Item(6),
            other => SlotIcon::Item(other),
        }
    } else {
        SlotIcon::Item(disabled_key(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modern_slots_match_gameplay_commands_rect_and_uv() {
        let layouts = slot_layouts(SlotStyle::Modern, 2, None);
        assert_eq!(layouts[0].frame, Rect::new(106.0, 24.0, 92.0, 92.0));
        assert_eq!(layouts[1].frame, Rect::new(24.0, 24.0, 72.0, 72.0));
        assert_eq!(
            layouts[0].uv_pixels,
            Rect::from_edges(72.0, 0.0, 164.0, 92.0)
        );
        assert_eq!(layouts[1].uv_pixels, Rect::from_edges(0.0, 0.0, 72.0, 72.0));
        assert_eq!(layouts[0].icon, Rect::new(110.0, 28.0, 84.0, 84.0));
        assert_eq!(layouts[1].icon, Rect::new(28.0, 28.0, 64.0, 64.0));
    }

    #[test]
    fn classic_slots_match_native_slot_control_geometry() {
        let layouts = slot_layouts(SlotStyle::Classic, 2, None);
        assert_eq!(layouts[0].frame, Rect::new(94.0, 10.0, 72.0, 72.0));
        assert_eq!(layouts[1].frame, Rect::new(30.0, 10.0, 56.0, 56.0));
        assert_eq!(
            layouts[0].uv_pixels,
            Rect::from_edges(56.0, 0.0, 128.0, 72.0)
        );
        assert_eq!(layouts[0].icon, Rect::new(98.0, 14.0, 68.0, 68.0));
        assert_eq!(layouts[1].icon, Rect::new(34.0, 14.0, 52.0, 52.0));
    }

    #[test]
    fn reorder_interpolates_reserve_icon_into_current_slot() {
        let layouts = slot_layouts(SlotStyle::Modern, 2, Some(0.0));
        assert_eq!(layouts[0].icon, Rect::new(28.0, 28.0, 64.0, 64.0));
        let layouts = slot_layouts(SlotStyle::Modern, 2, Some(1.0));
        assert_eq!(layouts[0].icon, Rect::new(110.0, 28.0, 84.0, 84.0));
        assert_eq!(
            interpolate_rect(
                Rect::new(0.0, 0.0, 10.0, 10.0),
                Rect::new(10.0, 20.0, 30.0, 40.0),
                0.5
            ),
            Rect::new(5.0, 10.0, 20.0, 25.0)
        );
    }

    #[test]
    fn disabled_slot_icon_availability_uses_blink_and_disabled_faces() {
        assert_eq!(slot_icon_asset(-1.0, false, false), SlotIcon::None);
        assert_eq!(slot_icon_asset(f64::NAN, false, false), SlotIcon::None);
        assert_eq!(slot_icon_asset(0., false, false), SlotIcon::Item(0));
        assert_eq!(slot_icon_asset(0., true, false), SlotIcon::Item(i32::MIN));
        assert_eq!(slot_icon_asset(6.0, false, false), SlotIcon::Item(6));
        assert_eq!(slot_icon_asset(14.0, false, true), SlotIcon::Item(14));
        assert_eq!(slot_icon_asset(6.0, true, true), SlotIcon::Item(14));
        assert_eq!(slot_icon_asset(6.0, true, false), SlotIcon::Item(-6));
        assert!(disabled_blink_highlight(1000.0, 950.1));
        assert!(!disabled_blink_highlight(1100.0, 950.1));
    }
}
