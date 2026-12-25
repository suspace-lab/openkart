//! GoItemSlot use restrictions. The HUD's unlock animation has its own clock.
use super::{Cast, Definition, Item, ItemRules};
use serde::Serialize;

impl Item {
    pub(super) fn locks_slots(self) -> bool {
        matches!(
            self,
            Self::SlotLock
                | Self::Talisman
                | Self::InfectedWaterFly
                | Self::InfectedBomb
                | Self::TimeInfectedBomb
                | Self::PumpkinBomb
        )
    }
}

impl Cast {
    pub(super) fn lock_post_ms(&self, def: &Definition) -> u32 {
        // A rejected story motion loses its anchor and ends immediately.
        // Preserve the original lock without replaying the rejected hit.
        let unplayed = if self.impact_anchor.is_none() {
            def.affect_ms
                .saturating_sub(self.end.saturating_sub(self.impact))
        } else {
            0
        };
        unplayed + def.life("post")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub(super) struct SlotLocks {
    until: u32,
    live: u32,
    grouped: bool,
    padlocks: u32,
    #[serde(skip_serializing_if = "is_zero")]
    talismans: u32,
    allow_angel: bool,
    deferred: bool,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

impl SlotLocks {
    pub(super) fn empty(&self) -> bool {
        self.live == 0 && !self.active()
    }

    pub(super) fn active(&self) -> bool {
        self.until != 0
    }

    pub(super) fn blocks(&self, item: Item) -> bool {
        self.active() && !(self.allow_angel && item == Item::Angel)
    }

    pub(super) fn enter(&mut self, item: Item, now: u32, life: u32) {
        // P3563 AFDD50 writes the exception on every registration, even
        // when a previous hit keeps the later deadline.
        self.allow_angel = matches!(item, Item::SlotLock | Item::Talisman);
        self.padlocks += u32::from(item == Item::SlotLock);
        self.talismans += u32::from(item == Item::Talisman);
        self.live += 1;
        self.until = self.until.max(now.saturating_add(life.clamp(2000, 7000)));
    }

    pub(super) fn finish_cast(&mut self, cast: &Cast, bank: &ItemRules, now: u32) {
        let Some(item) = Item::parse(&cast.name).filter(|i| i.locks_slots()) else {
            return;
        };
        // A large clock step can pass both the hit and the entire post phase.
        match cast.phase {
            "hit" if now - cast.end < cast.lock_post_ms(&bank.defs[&cast.name]) => return,
            "hit" | "post" => self.release(item, now),
            _ => {}
        }
    }

    pub(super) fn release(&mut self, item: Item, now: u32) {
        self.live -= 1;
        // Independent recipient counts (AA012A, 72C03E). Each family only
        // notifies GoItemSlot on its last release. Infections release individually.
        let family = match item {
            Item::SlotLock => Some(&mut self.padlocks),
            Item::Talisman => Some(&mut self.talismans),
            _ => None,
        };
        if let Some(count) = family {
            *count -= 1;
            if *count != 0 {
                // The common counter now exceeds the number of live casts.
                // Its only test is zero, so one bit suffices until unlock.
                self.grouped = self.active();
                return;
            }
        }
        if !self.active() {
            return;
        }
        if (self.live == 0 && !self.grouped) || self.until.abs_diff(now) < 50 {
            // AFDE38 clears the flag and time fields. Other registrations
            // can still have a release in flight within the 50 ms window.
            self.unlock();
        } else {
            self.deferred = true;
        }
    }

    pub(super) fn expire_deferred(&mut self, now: u32) {
        if self.deferred && now > self.until {
            self.unlock();
        }
    }

    fn unlock(&mut self) {
        self.until = 0;
        self.allow_angel = false;
        self.deferred = false;
        self.grouped = false;
    }
}
