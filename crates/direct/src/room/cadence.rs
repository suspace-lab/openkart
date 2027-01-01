/// Track only the preceding committed step. Direct room slots are 0..8.
/// Each row of the bit matrix represents one lower-numbered grid slot.
#[derive(Default)]
pub(super) struct Cadence {
    previous: u64,
}

impl Cadence {
    pub(super) fn due(&mut self, end: u32, contacts: &[(u64, [u8; 2])]) -> bool {
        let mut pairs = 0_u64;
        for &(_, [a, b]) in contacts {
            pairs |= 1_u64 << (a * 8 + b);
        }
        // Update history even on a scheduled send, so a sustained impact
        // never adds another baseline. Keep the regular schedule intact.
        let started = pairs & !self.previous != 0;
        self.previous = pairs;
        started || end == 1 || end % 3 == 0
    }
}

#[test]
fn first_impact_is_published_once_even_between_periodic_updates() {
    let mut cadence = Cadence::default();
    let pair = (0, [0, 1]);
    let other = (1, [1, 7]);
    for (end, events, expected) in [
        (1, vec![], true),
        (2, vec![pair], true),
        (3, vec![pair], true),
        (4, vec![pair], false),
        (5, vec![pair, other], true),
        (6, vec![other], true),
        (7, vec![], false),
        (8, vec![other], true),
        (9, vec![], true),
        (10, vec![pair, other], true),
        (11, vec![other, pair], false),
    ] {
        assert_eq!(cadence.due(end, &events), expected, "end={end}");
    }
}
