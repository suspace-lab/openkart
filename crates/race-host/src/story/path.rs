//! Select the initial Ex route once per driver, in registration order.
pub(super) fn select(cursor: &mut Option<usize>, count: usize, authored: u32, draw: u16) -> usize {
    // An explicit one-based ID only seeds an unassigned cursor. Automatic
    // registration advances even on the first driver, after seeding it.
    let next = if authored == 0 {
        (cursor.unwrap_or(usize::from(draw / 10) % count) + 1) % count
    } else {
        cursor.unwrap_or_else(|| {
            let index = (authored - 1) as usize;
            if index < count {
                index
            } else {
                0
            }
        })
    };
    *cursor = Some(next);
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_paths_advance_before_binding_and_wrap() {
        let mut cursor = None;
        let paths = [19, 0, 70, 44].map(|draw| select(&mut cursor, 4, 0, draw));
        assert_eq!(paths, [2, 3, 0, 1]);
        assert_eq!(select(&mut None, 4, 0, 30), 0);
        assert_eq!(select(&mut None, 1, 0, 32767), 0);
    }

    #[test]
    fn explicit_paths_initialize_but_do_not_advance_the_fleet_cursor() {
        let mut cursor = None;
        let paths = [3, 1, 0, 4, 0].map(|id| select(&mut cursor, 4, id, 0));
        assert_eq!(paths, [2, 2, 3, 3, 0]);
        assert_eq!(select(&mut None, 4, 6, 0), 0);
    }
}
