//! Ordered draw batches. Admission compares complete prepared GPU state; it
//! never sorts primitives or joins incomplete triangle-list draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Key {
    pub pipeline: usize,
    pub geometry: usize,
    pub texture: usize,
    pub environment: Option<usize>,
    pub drift_group: Option<u32>,
    pub parameters: [u32; 3],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Item {
    pub key: Key,
    pub first: u32,
    pub count: u32,
    pub mergeable: bool,
    pub drift_translucent: bool,
}
impl Item {
    fn append(&mut self, next: Self) -> bool {
        if !self.mergeable
            || !next.mergeable
            || self.drift_translucent != next.drift_translucent
            || self.key != next.key
            || self.count == 0
            || next.count == 0
            || self.count % 3 != 0
            || next.count % 3 != 0
            || self.first.checked_add(self.count) != Some(next.first)
        {
            return false;
        }
        let Some(count) = self.count.checked_add(next.count) else {
            return false;
        };
        self.count = count;
        true
    }
}
pub(super) struct Ordered<I: Iterator<Item = Item>>(std::iter::Peekable<I>);
pub(super) fn ordered<I: IntoIterator<Item = Item>>(items: I) -> Ordered<I::IntoIter> {
    Ordered(items.into_iter().peekable())
}
impl<I: Iterator<Item = Item>> Iterator for Ordered<I> {
    type Item = Item;
    fn next(&mut self) -> Option<Item> {
        let mut item = self.0.next()?;
        while let Some(next) = self.0.peek().copied() {
            if !item.append(next) {
                break;
            }
            self.0.next();
        }
        Some(item)
    }
}
// Compare final ordered draws, after merging, with the previous occupant of
// the same ordinal. The adapter owns all other (view-constant) fields.
// A separate display tail preserves the original HDR resolve boundary.
pub(super) fn refresh<T>(
    items: &mut Vec<T>,
    display: &mut Vec<Item>,
    hdr: bool,
    draws: impl Iterator<Item = Item>,
    read: impl Fn(&T) -> &Item,
    build: impl Fn(usize, Item) -> T,
) -> usize {
    let mut rebuilt = 0;
    let mut ordinal = 0;
    let mut emit = |draw| {
        if let Some(old) = items.get_mut(ordinal) {
            if *read(old) != draw {
                *old = build(ordinal, draw);
                rebuilt += 1;
            }
        } else {
            items.push(build(ordinal, draw));
            rebuilt += 1;
        }
        ordinal += 1;
    };
    for draw in draws {
        if hdr && draw.key.drift_group.is_none() {
            display.push(draw);
        } else {
            emit(draw);
        }
    }
    display.drain(..).for_each(emit);
    items.truncate(ordinal);
    rebuilt
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(first: u32, count: u32) -> Item {
        Item {
            key: Key {
                pipeline: 2,
                geometry: 3,
                texture: 4,
                environment: Some(5),
                drift_group: None,
                parameters: [0, 256, 512],
            },
            first,
            count,
            mergeable: true,
            drift_translucent: false,
        }
    }
    #[test]
    fn adjacent_batches_preserve_the_exact_primitive_index_stream() {
        let input = [item(0, 3), item(3, 6), item(9, 3), item(40, 6), item(46, 3)];
        let output: Vec<_> = ordered(input).collect();
        assert_eq!(output, [item(0, 12), item(40, 9)]);
        let expand = |rows: &[Item]| {
            rows.iter()
                .flat_map(|i| i.first..i.first + i.count)
                .collect::<Vec<_>>()
        };
        assert_eq!(expand(&input), expand(&output));
    }
    #[test]
    fn every_gpu_binding_and_nonmergeable_order_is_a_barrier() {
        for kind in 0..7 {
            let mut second = item(3, 3);
            match kind {
                0 => second.key.pipeline += 1,
                1 => second.key.geometry += 1,
                2 => second.key.texture += 1,
                3 => second.key.environment = None,
                4 => second.key.parameters[0] += 256,
                5 => second.key.parameters[1] += 256,
                _ => second.key.parameters[2] += 256,
            }
            assert_eq!(ordered([item(0, 3), second]).count(), 2);
        }
        let mut transparent = item(3, 3);
        transparent.mergeable = false;
        assert_eq!(ordered([item(0, 3), transparent, item(6, 3)]).count(), 3);
    }
    #[test]
    fn incomplete_primitives_empty_draws_and_overflow_never_join() {
        for (a, b) in [
            (item(0, 2), item(2, 1)),
            (item(0, 0), item(0, 3)),
            (item(u32::MAX - 1, 3), item(1, 3)),
            (item(0, u32::MAX), item(u32::MAX, 3)),
        ] {
            assert_eq!(ordered([a, b]).collect::<Vec<_>>(), [a, b]);
        }
    }

    #[test]
    fn refresh_preserves_hdr_tail_order_and_invalidates_changed_bindings() {
        let mut items = Vec::<Item>::new();
        let mut tail = Vec::new();
        let a = item(0, 3);
        let mut b = item(9, 3);
        b.key.drift_group = Some(1);
        let mut c = b;
        c.key.parameters[0] = 256;
        let mut run = |input: &[Item], expected: &[Item], changed| {
            let count = refresh(
                &mut items,
                &mut tail,
                true,
                ordered(input.iter().copied()),
                |i| i,
                |_, i| i,
            );
            assert_eq!(items, expected);
            assert_eq!(count, changed);
            assert!(tail.is_empty());
        };
        run(&[a, b], &[b, a], 2);
        run(&[a, b], &[b, a], 0);
        run(&[a, c], &[c, a], 1);
        run(&[c], &[c], 0);
        run(&[], &[], 0);
        run(&[a, item(3, 3)], &[item(0, 6)], 1);
    }
}
