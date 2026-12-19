//! Complete mutable kart state, without a public buffer or JSON roundtrip.
use super::{drift_infinite, BoosterHudEvent, Kart, LEN};

#[derive(Clone)]
pub(crate) struct Checkpoint {
    values: [f64; LEN],
    flags: [u8; super::FLAG_LEN],
    special_queries: [f64; 150],
    special_hits: [f64; 100],
    mode: [f64; 64],
    drift_infinite: Option<drift_infinite::Charge>,
    booster_hud_event: Option<BoosterHudEvent>,
}
impl Checkpoint {
    pub(crate) fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self
                .drift_infinite
                .as_ref()
                .map_or(0, |x| x.pending.capacity() * std::mem::size_of::<f64>())
    }
}
pub(crate) fn capture(k: &Kart) -> Checkpoint {
    Checkpoint {
        values: k.values,
        flags: k.flags,
        special_queries: k.special_queries,
        special_hits: k.special_hits,
        mode: k.mode,
        drift_infinite: k.drift_infinite.clone(),
        booster_hud_event: k.booster_hud_event,
    }
}
pub(crate) fn restore(k: &mut Kart, x: &Checkpoint) {
    k.values = x.values;
    k.flags = x.flags;
    k.special_queries = x.special_queries;
    k.special_hits = x.special_hits;
    k.mode = x.mode;
    k.drift_infinite = x.drift_infinite.clone();
    k.booster_hud_event = x.booster_hud_event;
}
