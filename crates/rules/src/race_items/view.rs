//! Snapshot projection for a local viewer or a skipped network frame.
use super::*;
use crate::item_presentation::Mat4;
use serde::Deserialize;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Visible {
    pub cast: u64,
    pub item: Item,
    pub phase: String,
    pub owner: usize,
    pub target: usize,
    pub at: u32,
    pub until: u32,
    pub flight: Option<Mat4>,
    pub ground: Option<Mat4>,
    pub from: Point,
}
impl PhaseEvent {
    pub(super) fn recent(&self, now: u32) -> bool {
        // Keep longer-lived transitions across skipped snapshots. Transient
        // sound cues still have the original half-second horizon.
        let retained = match self.phase.as_str() {
            "cloudScreen" => {
                return now.saturating_sub(self.time) <= self.cloud_ms.unwrap_or(cloud::SCREEN_MS)
            }
            "set" => self.anchor.is_some(),
            "hit" | "small" => true,
            "use" => matches!(self.item, Some(Item::Ufo | Item::Magnet)),
            _ => false,
        };
        now.saturating_sub(self.time) <= if retained { 6000 } else { 500 }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LockArt {
    Freeze,
    Pumpkin,
    Talisman,
}

/// A sampled overlay, including its invisible blink frames. Never gates input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotLockView {
    pub art: LockArt,
    pub covered: [bool; 3],
    pub opacity: u8,
}

impl Inventory {
    fn lock_view(&self, seat: usize, casts: &[Cast], now: u32) -> Option<SlotLockView> {
        let (art, entered) = self.lock_face?;
        let locked = self.slot_locks.active();
        let talisman = self.talisman_until.is_some();
        // F8B928 starts the blink only on the final display release. Read the
        // actual post phases so steering escapes and skipped frames agree.
        let mut release = None;
        for cast in casts
            .iter()
            .filter(|c| c.target == seat && c.hit && c.end > now)
        {
            let Some(item) = Item::parse(&cast.name) else {
                continue;
            };
            let tail = if locked && item.locks_slots() {
                2000
            } else if talisman && item == Item::Talisman {
                500
            } else {
                continue;
            };
            let at = if cast.phase == "post" {
                cast.end.saturating_sub(tail).max(cast.impact)
            } else if matches!(cast.phase, "hit" | "escape") {
                cast.end
            } else {
                continue;
            };
            release = Some(release.unwrap_or(0).max(at));
        }
        let opacity = if let Some(elapsed) = now.checked_sub(release?) {
            let duration = if art == LockArt::Talisman { 500 } else { 2000 };
            if elapsed >= duration || elapsed % 500 < 250 {
                0
            } else {
                255
            }
        } else {
            (now.saturating_sub(entered).min(500) * 255 / 500) as u8
        };
        // The local talisman panel also exempts Angel (72BE6A). This affects
        // the overlay only, never the separate talisman action restriction.
        let covered = [self.slot, self.reserve[0], self.reserve[1]].map(|item| {
            if art == LockArt::Talisman {
                item != Some(Item::Angel)
            } else {
                item.is_none_or(|item| self.slot_locks.blocks(item))
            }
        });
        Some(SlotLockView {
            art,
            covered,
            opacity,
        })
    }
}

/// Self-contained live stages and a short phase history survive skipped network
/// frames. The pack, geometry and physics controllers stay local.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemView {
    pub now: u32,
    pub active: Vec<Visible>,
    pub cues: Vec<PhaseEvent>,
    pub taken: Vec<u32>,
    pub allies: [u8; 8],
    pub aims: [Aim; 8],
    #[serde(default)]
    pub aiming_rockets: u8,
    #[serde(default, skip_serializing_if = "no_talismans")]
    pub talismans: [Option<Talisman>; 8],
    pub capacity: [u8; 8],
    pub scan_mask: u8,
    pub balloons: [u8; 8],
    pub scanned: Vec<Vec<f64>>,
    /// Ordinary HUD icons and lock flags. Scans use the actual inventory.
    pub slots: Vec<([f64; 3], [bool; 3])>,
    #[serde(default, skip_serializing_if = "no_locks")]
    pub slot_locks: [Option<SlotLockView>; 8],
    /// One visible acquisition icon per driver, sampled at the snapshot time.
    #[serde(default, skip_serializing_if = "no_pickups")]
    pub pickups: [Option<u8>; 8],
}
fn no_locks(locks: &[Option<SlotLockView>; 8]) -> bool {
    locks.iter().all(Option::is_none)
}
fn no_pickups(pickups: &[Option<u8>; 8]) -> bool {
    pickups.iter().all(Option::is_none)
}
fn no_talismans(t: &[Option<Talisman>; 8]) -> bool {
    t.iter().all(Option::is_none)
}
impl ItemView {
    pub fn aim(&self, slot: usize) -> Option<Option<usize>> {
        match self.aims.get(slot)? {
            Aim::Idle => None,
            Aim::Seeking | Aim::Tracking(..) => Some(None),
            Aim::Locked(target) => Some(Some(*target)),
        }
    }
    pub fn hidden(&self, focus: usize, other: usize) -> bool {
        other != focus
            && other < 8
            && focus < 8
            && self.allies[focus] & (1 << other) == 0
            && self.active.iter().any(|c| {
                c.item == Item::TigerGhost
                    && c.target == other
                    && c.phase == "hit"
                    && c.until > self.now
            })
    }
    pub fn scanned(&self, focus: usize) -> Option<Vec<Vec<f64>>> {
        (focus < 8 && self.scan_mask & (1 << focus) != 0).then(|| {
            self.scanned
                .iter()
                .enumerate()
                .map(|(i, slots)| {
                    if self.allies[focus] & (1 << i) == 0 {
                        slots.clone()
                    } else {
                        vec![]
                    }
                })
                .collect()
        })
    }
    pub fn validate(&self, count: usize, step: u32, boxes: usize) -> bool {
        self.talismans
            .iter()
            .flatten()
            .all(|t| t.settled <= t.matched && t.matched <= 5 && t.keys.iter().all(|k| *k < 4))
            && self.aims.iter().enumerate().all(|(i, a)| match *a {
                Aim::Tracking(j, bits) => {
                    i < count && j < count && i != j && (0.5..1.).contains(&f32::from_bits(bits))
                }
                Aim::Locked(j) => i < count && j < count && i != j,
                Aim::Seeking => i < count,
                Aim::Idle => self.aiming_rockets & (1 << i) == 0,
            })
            && self.balloons.iter().all(|b| *b <= 2)
            && self.capacity.iter().all(|n| *n <= 3)
            && self.now == step.saturating_sub(1).saturating_mul(TICK_MS)
            && self.slots.len() == count
            && count <= 8
            && self.slot_locks[count..].iter().all(Option::is_none)
            && self.pickups[count..].iter().all(Option::is_none)
            && self.slots.iter().all(|s| {
                s.0.iter()
                    .all(|x| x.is_finite() && x.fract() == 0. && (-1.0..=255.0).contains(x))
            })
            && (self.scanned.is_empty()
                || self.scanned.len() == count
                    && self
                        .scanned
                        .iter()
                        .all(|s| s.len() <= 3 && s.iter().all(|n| n.is_finite())))
            && self.taken.len() == boxes
            && boxes <= 4096
            && self.cues.len() <= 1024
            && self.active.len() <= 1024
            && self.cues.iter().all(|c| {
                c.owner < count
                    && c.target < count
                    && c.time <= self.now
                    && (c.item.is_some()
                        || (c.phase == "eaten"
                            && c.owner == c.target
                            && c.cast.is_none()
                            && c.anchor.is_none()))
                    && c.cloud_ms.is_none_or(|ms| {
                        c.phase == "cloudScreen"
                            && c.item == Some(Item::Cloud2)
                            && ms <= cloud::SCREEN_MS
                    })
                    && c.phase.len() <= 32
                    && c.anchor.is_none_or(|p| p.into_iter().all(f64::is_finite))
            })
            && self.active.iter().all(|c| {
                c.owner < count
                    && c.target < count
                    && c.at <= c.until
                    && c.phase.len() <= 32
                    && c.from
                        .iter()
                        .chain(c.flight.iter().flatten())
                        .chain(c.ground.iter().flatten())
                        .all(|v| v.is_finite())
            })
    }
}
impl ItemState {
    pub fn presentation(&self) -> ItemView {
        let scan_mask = self
            .cars
            .iter()
            .enumerate()
            .fold(0, |m, (i, c)| m | (u8::from(c.scan_until > self.step) << i));
        let balloons = std::array::from_fn(|i| match self.cars.get(i) {
            Some(c) if c.pop_until > self.step => 1,
            Some(c) if c.balloon_ready > self.step => 2,
            _ => 0,
        });
        let mut pickups = [None; 8];
        let slots = self
            .cars
            .iter()
            .enumerate()
            .map(|(i, car)| {
                let (icons, disabled, notice) = car.hud(self.step, self.now);
                pickups[i] = notice;
                (icons, disabled)
            })
            .collect();
        ItemView {
            now: self.now,
            slot_locks: std::array::from_fn(|i| {
                self.cars.get(i)?.lock_view(i, &self.casts, self.now)
            }),
            balloons,
            capacity: self.capacity,
            allies: self.allies,
            talismans: std::array::from_fn(|i| self.cars.get(i).and_then(|c| c.talisman)),
            aims: std::array::from_fn(|i| self.cars.get(i).map_or(Aim::Idle, |c| c.aim)),
            aiming_rockets: self.cars.iter().enumerate().fold(0, |mask, (i, c)| {
                mask | (u8::from(c.held_item == Some(Item::Rocket)) << i)
            }),
            scan_mask,
            scanned: if scan_mask == 0 {
                vec![]
            } else {
                self.cars
                    .iter()
                    .map(|c| c.names().map(slot_icon).collect())
                    .collect()
            },
            active: self
                .casts
                .iter()
                .filter_map(|c| {
                    if c.end <= self.now || c.start > self.now {
                        return None;
                    }
                    Some(Visible {
                        cast: c.id,
                        item: Item::parse(&c.name)?,
                        phase: if c.hit { c.phase } else { "use" }.into(),
                        owner: c.owner,
                        target: c.target,
                        at: if c.hit { c.impact } else { c.start },
                        until: if c.hit { c.end } else { c.impact },
                        flight: c.flight.as_ref().map(|f| f.matrix),
                        ground: c
                            .cloud
                            .as_ref()
                            .map(|v| v.pose(c.from))
                            .or_else(|| c.mine_pose(self.now))
                            .or_else(|| {
                                if !c.hit || c.phase == "set" {
                                    c.banana_pose.as_deref().copied()
                                } else {
                                    None
                                }
                            })
                            .or(c.impact_anchor),
                        from: c.from,
                    })
                })
                .collect(),
            cues: self.history.events.clone(),
            taken: self
                .ready
                .iter()
                .map(|&t| {
                    if t > self.step {
                        self.now
                            .saturating_add(((t - self.step) as u32).saturating_mul(TICK_MS))
                    } else {
                        0
                    }
                })
                .collect(),
            slots,
            pickups,
        }
    }
}

#[test]
fn phase_history_is_bounded_and_older_events_decode_without_anchor() {
    let mut state = ItemState::new(2, 0, 1);
    for _ in 0..1025 {
        state.signal(Item::Banana, "hit", 1, 0);
    }
    let mut v = state.presentation();
    assert_eq!(v.cues.len(), 1024);
    assert_eq!(v.cues[0].serial, 2);
    assert!(v.validate(2, 1, 0));
    let old = serde_json::to_value(&v.cues[0]).unwrap();
    assert!(old.get("anchor").is_none());
    let mut event: PhaseEvent = serde_json::from_value(old).unwrap();
    assert!(event.anchor.is_none() && event.recent(501) && !event.recent(6001));
    event.phase = "warn".into();
    assert!(!event.recent(501));
    v.cues[0].anchor = Some([f64::NAN; 3]);
    assert!(!v.validate(2, 1, 0));
}
