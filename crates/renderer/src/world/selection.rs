//! Frame-local ordered view selection. A view can be requested by several
//! draw commands, each with its own phase.
pub(super) fn select(
    out: &mut Vec<(u32, u8)>,
    draws: impl Iterator<Item = (u32, u32)>,
    active: Option<u32>,
) {
    out.clear();
    out.extend(draws.map(|(view, phase)| (view, 1 << phase)));
    out.extend(active.map(|view| (view, 0)));
    out.sort_unstable_by_key(|&(view, _)| view);
    out.dedup_by(|next, previous| {
        if next.0 != previous.0 {
            return false;
        }
        previous.1 |= next.1;
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn combines_phases_in_view_order_and_keeps_an_active_view_without_draws() {
        let mut selected = Vec::new();
        select(
            &mut selected,
            [(9, 2), (2, 3), (9, 1), (2, 3), (0, 4), (u32::MAX, 0)].into_iter(),
            Some(2),
        );
        assert_eq!(selected, [(0, 16), (2, 8), (9, 6), (u32::MAX, 1)]);
        let pointer = selected.as_ptr();
        select(&mut selected, [(2, 0), (2, 2)].into_iter(), Some(1));
        assert_eq!(selected.as_ptr(), pointer);
        assert_eq!(selected, [(1, 0), (2, 5)]);
        select(&mut selected, std::iter::empty(), None);
        assert!(selected.is_empty());
    }
}
