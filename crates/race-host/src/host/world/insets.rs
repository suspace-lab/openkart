//! P3563 cut-in windows. Events use grid IDs, even when the displayed driver
//! has been moved to the front of the presentation feed.
use super::*;
use crate::host::hud::InsetPanel;
use openkart_race_engine::{InsetCamera, InsetPose, InsetShot};
use openkart_rules::race_items::{Item, ItemView, PhaseEvent};
mod render;

const LEFT: usize = 0;
const RIGHT: usize = 1;
const MIRROR: usize = 2;
const CUT_MS: [u32; 2] = [2900, 5166];
const STRESS_MS: [u32; 3] = [833, 2499, 833];
type Field = [Option<InsetPose>; 8];

#[derive(Clone, Copy, PartialEq, Debug)]
struct Shot {
    slot: usize,
    lens: InsetShot,
}
impl Shot {
    fn follow(slot: usize) -> Self {
        Self {
            slot,
            lens: InsetShot::Surround,
        }
    }
}

fn cut(view: &ItemView, focus: usize, e: &PhaseEvent) -> Option<(usize, Shot)> {
    use Item::*;
    let victim = e.target;
    if e.item == Some(Ufo) && e.phase == "use" {
        let slot = if victim == e.owner {
            view.active
                .iter()
                .find(|c| Some(c.cast) == e.cast && c.item == Ufo)?
                .target
        } else {
            victim
        };
        return (slot != focus && slot < 8 && view.allies[focus] & (1 << slot) != 0)
            .then_some((RIGHT, Shot::follow(slot)));
    }
    if e.owner != focus {
        return None;
    }
    // The visual choice is stable across network re-delivery and independent
    // of the item solver's random stream.
    let seed = e.serial.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let shot = match (e.item?, e.phase.as_str()) {
        (Magnet, "use") => Shot {
            slot: focus,
            lens: InsetShot::Magnet,
        },
        (item @ (WaterBomb | CokeBomb | InfectedBomb | SnowBomb), "set") => {
            let center = e.anchor.or_else(|| {
                view.active
                    .iter()
                    .find(|c| {
                        c.item == item
                            && c.owner == focus
                            && e.cast.map_or(c.at == e.time, |id| c.cast == id)
                    })
                    .map(|c| c.from)
            })?;
            Shot {
                slot: focus,
                lens: InsetShot::Spot {
                    center,
                    degrees: (seed % 360) as u16,
                },
            }
        }
        (
            Banana | BigBanana | Mine | DuckMine | EggMine | GoldEggMine | SpringMine
            | CogWheelMine | ForceZone | Barricade | Ufo,
            "hit",
        ) => Shot::follow(victim),
        (WaterMine, "hit") if victim != focus => Shot::follow(victim),
        (
            Rocket | CokeRocket | GoldRocket | TigerRocket | LockdownRocket | BlockRocket
            | DinoClawRocket | DeliveryRocket | LionMaskRocket | PantherRocket,
            "hit" | "small",
        ) => Shot {
            slot: victim,
            lens: InsetShot::Gaze {
                side: seed & 1 != 0,
            },
        },
        _ => return None,
    };
    Some((LEFT, shot))
}

#[derive(Default)]
struct Cuts {
    focus: Option<usize>,
    last: u64,
    now: u32,
    team: bool,
    podium: Option<u32>,
    serials: [u64; 2],
    windows: [Option<(Shot, u32)>; 2],
}
impl Cuts {
    fn observe(&mut self, view: &ItemView, focus: usize, clock: u32) {
        if self.focus != Some(focus) || view.now < self.now {
            *self = Self {
                focus: Some(focus),
                ..Default::default()
            };
        }
        self.now = view.now;

        for e in &view.cues {
            if e.serial <= self.last {
                continue;
            }
            self.last = e.serial;
            if let Some((window, shot)) = cut(view, focus, e) {
                let age = view.now.saturating_sub(e.time);
                if age < CUT_MS[window] {
                    self.serials[window] = e.serial;
                    self.windows[window] = Some((shot, clock.saturating_sub(age)));
                }
            }
        }
    }
    fn results(&mut self, now: u32, first: Option<usize>) {
        if !self.team {
            return;
        }
        if let Some(slot) = first {
            let deadline = self.podium.get_or_insert_with(|| now.saturating_add(1000));
            if *deadline != u32::MAX && now >= *deadline {
                self.serials[RIGHT] = 0;
                self.windows[RIGHT] = Some((Shot::follow(slot), now));
                *deadline = u32::MAX;
            }
        }
    }
}

#[derive(Default)]
struct Warning {
    sirens: u8,
    fly_remaining: Option<u32>,
}

impl Warning {
    fn observe(view: &ItemView, focus: usize) -> Self {
        let mut tag = Self::default();
        for row in &view.active {
            if !(row.at..row.until).contains(&view.now) {
                continue;
            }
            match (row.item, row.phase.as_str()) {
                (Item::Siren | Item::SirenShield, "use") | (Item::SirenShield, "siren")
                    if row.owner < 8 =>
                {
                    tag.sirens |= 1 << row.owner
                }
                (
                    Item::WaterFly
                    | Item::InfectedWaterFly
                    | Item::SnowWaterFly
                    | Item::WaterbombFly
                    | Item::HoneyBee,
                    "use",
                ) if row.target == focus => {
                    let remaining = row.until - view.now;
                    tag.fly_remaining = Some(tag.fly_remaining.unwrap_or(0).max(remaining));
                }
                _ => {}
            }
        }
        tag
    }
}

#[derive(Default, Copy, Clone)]
enum Alert {
    #[default]
    Off,
    Enter(u32),
    Loop(u32),
    Drain(u32, u32),
    Exit(u32),
}
impl Alert {
    fn tick(&mut self, now: u32, active: bool) -> Option<(usize, u32)> {
        use Alert::*;
        *self = match *self {
            Off if active => Enter(now),
            Enter(at) if now.saturating_sub(at) >= 500 => Loop(now),
            Loop(at) if !active => {
                Drain(at, now.saturating_add(1000 - now.saturating_sub(at) % 1000))
            }
            Drain(_, end) if now >= end => Exit(now),
            Exit(at) if now.saturating_sub(at) >= 500 => Off,
            state => state,
        };
        match *self {
            Off => None,
            Enter(at) => Some((0, now - at)),
            Loop(at) | Drain(at, _) => Some((1, (now - at) % 1000)),
            Exit(at) => Some((2, now - at)),
        }
    }
}

fn rear_target(field: &Field, focus: usize, warning: &Warning) -> Option<(usize, bool)> {
    let p = field[focus]?;
    let mut best = 2500.;
    let mut tagged = false;
    let mut target = None;
    for (slot, q) in field.iter().enumerate() {
        let Some(q) = q else { continue };
        let d: [f64; 3] = std::array::from_fn(|i| p.position[i] - q.position[i]);
        let d2 = d.iter().map(|x| x * x).sum::<f64>();
        if d2 < best && (0..3).map(|i| d[i] * p.forward[i]).sum::<f64>() > 2. {
            // A closer ordinary kart replaces the camera subject but does
            // not cancel a tag already assigned during this traversal.
            tagged |= warning.sirens & (1 << slot) != 0;
            target = Some((slot, tagged && warning.fly_remaining.is_none()));
            best = d2;
        }
    }
    target
}

// The fly warning has its own stage clock. A nearby trailing kart
// is required for the mirror image, not for this overlay.
fn fly_warning(state: &mut Option<(u32, u32)>, now: u32, remaining: Option<u32>) -> Option<u32> {
    // Carry the expected impact onto the display clock. Skipping the impact
    // frame must not restart the exit animation on the next draw.
    if let Some(ms) = remaining {
        let start = state
            .filter(|&(_, end)| now.saturating_sub(end) < 500)
            .map_or(now, |(start, _)| start);
        *state = Some((start, now.saturating_add(ms)));
    }
    let (at, end) = state.as_mut()?;
    if remaining.is_none() {
        *end = (*end).min(now);
    }
    if now.saturating_sub(*end) >= 500 {
        *state = None;
        return None;
    }
    Some(now.saturating_sub(*at))
}

#[derive(Default)]
struct Stress {
    warning: Warning,
    tagged: bool,
    stage: usize,
    start: Option<u32>,
    // Losing a target keeps this exact viewing transform through exit.
    pose: Option<(InsetPose, [f64; 3])>,
    last: Option<u32>,
}
fn due(last: Option<u32>, now: u32) -> bool {
    last.is_none_or(|t| now.saturating_sub(t) > 100)
}
impl Stress {
    fn plan(
        &mut self,
        enabled: bool,
        now: u32,
        field: &Field,
        focus: usize,
    ) -> Option<(u32, bool)> {
        if !enabled {
            *self = Self::default();
            return None;
        }
        let age = self.tick(now, field, focus)?;
        Some((age, due(self.last, now)))
    }
    fn tick(&mut self, now: u32, field: &Field, focus: usize) -> Option<u32> {
        let target = rear_target(field, focus, &self.warning);
        if target.is_none() {
            self.tagged = false;
        }
        if self.stage == 0
            || self.stage == 3
            || self.last.is_none_or(|t| now.saturating_sub(t) >= 100)
        {
            if let Some((slot, tagged)) = target {
                self.tagged = tagged;
                self.pose = Some((field[focus]?, field[slot]?.position));
                if self.stage == 0 || self.stage == 3 {
                    self.stage = 1;
                    self.start = None;
                    self.last = None;
                }
            }
        }
        if self.stage == 0 {
            return None;
        }
        let age = now.saturating_sub(*self.start.get_or_insert(now));
        if age < STRESS_MS[self.stage - 1] {
            return Some(age);
        }
        if self.stage == 3 {
            *self = Self::default();
            return None;
        }
        self.stage += 1;
        self.start = None;
        Some(0)
    }
}

#[derive(Default)]
pub(super) struct Insets {
    cuts: Cuts,
    stress: Stress,
    alert: Alert,
    fly: Option<(u32, u32)>,
    warning_panel: render::WarningPanel,
    field: Field,
    identity: Option<(u32, usize)>,
    clock: u32,
    windows: [render::Window; 3],
    pub(super) passes: u32,
}

impl Insets {
    pub(super) fn begin(
        &mut self,
        renderer: &mut BevyRenderer,
        obs: &FrameObservation,
        focus: usize,
    ) {
        let key = (obs.revision.generation, focus);
        let now = obs.time_ms as u32;
        if self.identity.is_some_and(|prev| prev != key) || now < self.clock {
            self.dispose(renderer);
        }
        self.identity = Some(key);
        self.clock = now;
    }
    pub(super) fn observe_fleet(
        &mut self,
        renderer: &BevyRenderer,
        fleet: u32,
        count: usize,
    ) -> Result<(), RuntimeError> {
        self.field = [None; 8];
        for slot in 1..=count.min(7) {
            self.field[slot] = renderer.inset_fleet_pose(fleet, slot as u32)?;
        }
        Ok(())
    }
    pub(super) fn observe(&mut self, media: &crate::item_media::ItemMedia, clock: u32) {
        if !media.targets.is_empty() || media.focus >= 8 {
            return;
        }
        self.stress.warning = Warning::observe(&media.view, media.focus);
        self.cuts.observe(&media.view, media.focus, clock);
        self.cuts.team = media.teams;
        self.field = [None; 8];
        for (slot, (&p, m)) in media.positions.iter().zip(&media.poses).take(8).enumerate() {
            let column = |i: usize| [m[i], m[i + 2], -m[i + 1]];
            self.field[slot] = Some(InsetPose {
                position: p,
                right: column(0),
                forward: column(4).map(|v| -v),
                up: column(8),
            });
        }
    }
    pub(super) fn dispose(&mut self, renderer: &mut BevyRenderer) {
        self.warning_panel.dispose(renderer);
        for w in &mut self.windows {
            w.dispose(renderer)
        }
        *self = Self::default();
    }
    pub(super) fn resize(&mut self, renderer: &mut BevyRenderer) {
        self.warning_panel.dispose(renderer);
        for w in &mut self.windows {
            w.dispose(renderer)
        }
        self.stress.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pose(x: f64, z: f64) -> Option<InsetPose> {
        Some(InsetPose {
            position: [x, 0., z],
            forward: [0., 0., -1.],
            ..Default::default()
        })
    }

    fn trailing(field: &Field, focus: usize) -> Option<usize> {
        rear_target(field, focus, &Warning::default()).map(|(slot, _)| slot)
    }

    #[test]
    fn fly_overlay_retires_after_its_own_exit_without_requiring_a_rear_car() {
        let mut state = None;
        assert_eq!(fly_warning(&mut state, 110, None), None);
        assert_eq!(fly_warning(&mut state, 150, Some(100)), Some(0));
        assert_eq!(fly_warning(&mut state, 150, Some(100)), Some(0));
        assert_eq!(fly_warning(&mut state, 250, None), Some(100));
        assert_eq!(fly_warning(&mut state, 749, None), Some(599));
        assert_eq!(fly_warning(&mut state, 750, None), None);
        assert_eq!(fly_warning(&mut state, 800, Some(100)), Some(0));
        assert_eq!(fly_warning(&mut state, 1400, None), None);
        assert_eq!(fly_warning(&mut state, 1500, Some(300)), Some(0));
        assert_eq!(fly_warning(&mut state, 1550, None), Some(50));
        assert_eq!(fly_warning(&mut state, 2050, None), None);
    }

    #[test]
    fn siren_finishes_current_cycle_even_if_target_changes() {
        let mut alert = Alert::default();
        assert_eq!(alert.tick(1, false), None);
        assert_eq!(alert.tick(10, true), Some((0, 0)));
        assert_eq!(alert.tick(509, false), Some((0, 499)));
        assert_eq!(alert.tick(510, false), Some((1, 0)));
        assert_eq!(alert.tick(1510, false), Some((1, 0)));
        assert_eq!(alert.tick(2509, true), Some((1, 999)));
        assert_eq!(alert.tick(2510, true), Some((2, 0)));
        assert_eq!(alert.tick(3009, false), Some((2, 499)));
        assert_eq!(alert.tick(3010, true), None);
        assert_eq!(alert.tick(3011, true), Some((0, 0)));
    }

    #[test]
    fn siren_tag_uses_rear_traversal_and_local_fly_priority() {
        use openkart_rules::race_items::Visible;
        let mut field = [None; 8];
        field[4] = pose(0., 0.);
        field[0] = pose(0., 9.);
        field[1] = pose(0., 6.);
        let row = Visible {
            cast: 0,
            item: Item::SirenShield,
            phase: "siren".into(),
            owner: 0,
            target: 0,
            at: 0,
            until: 1000,
            from: [0.; 3],
            ground: None,
            flight: None,
        };
        let mut view = ItemView::default();
        view.active.push(row.clone());
        let select = |v: &ItemView| rear_target(&field, 4, &Warning::observe(v, 4));
        assert_eq!(select(&view), Some((1, true)));
        view.active.push(Visible {
            item: Item::WaterFly,
            phase: "use".into(),
            target: 4,
            ..row
        });
        assert_eq!(select(&view), Some((1, false)));
        view.active[1].target = 1;
        assert_eq!(select(&view), Some((1, true)));
        view.now = 1000;
        assert_eq!(select(&view), Some((1, false)));
    }

    #[test]
    fn strict_trailing_thresholds_and_order_use_actual_primary() {
        let mut field = [None; 8];
        field[3] = pose(0., 0.);
        for (z, accepted) in [
            (49.99, true),
            (50., false),
            (50.01, false),
            (1.99, false),
            (2., false),
            (2.01, true),
        ] {
            field[5] = pose(0., z);
            assert_eq!(trailing(&field, 3), accepted.then_some(5));
        }
        field[5] = pose(7., 4.);
        field[2] = pose(-7., 4.);
        field[0] = pose(0., -3.);
        assert_eq!(trailing(&field, 3), Some(2));
        field[5] = pose(6., 4.);
        assert_eq!(trailing(&field, 3), Some(5));
        assert!(!due(Some(15), 115));
        assert!(due(Some(15), 116));
    }

    #[test]
    fn disabling_mirror_cancels_both_pass_and_panel() {
        let mut stress = Stress::default();
        let mut field = [None; 8];
        field[4] = pose(0., 0.);
        field[1] = pose(0., 8.);
        assert!(VideoSettings::default().stress_mirror);
        assert_eq!(stress.plan(true, 10, &field, 4), Some((0, true)));
        stress.last = Some(10);
        assert_eq!(stress.plan(true, 110, &field, 4), Some((100, false)));
        assert_eq!(stress.plan(false, 111, &field, 4), None);
        assert!(stress.pose.is_none());
        assert_eq!(stress.plan(false, 500, &field, 4), None);
        assert_eq!(stress.plan(true, 501, &field, 4), Some((0, true)));
    }

    #[test]
    fn stress_acceptance_does_not_extend_a_phase_or_skip_exit() {
        let mut s = Stress::default();
        let mut f = [None; 8];
        f[1] = pose(0., 0.);
        f[0] = pose(1., 9.);
        assert_eq!(s.tick(10, &f, 1), Some(0));
        s.last = Some(10);
        f[0] = pose(2., 6.);
        s.tick(109, &f, 1);
        assert_eq!(s.pose.unwrap().1[0], 1.);
        s.tick(110, &f, 1);
        assert_eq!(s.pose.unwrap().1[0], 2.);
        assert_eq!(s.tick(842, &f, 1), Some(832));
        assert_eq!(s.tick(843, &f, 1), Some(0));
        assert_eq!(s.stage, 2);
        f[0] = None;
        assert_eq!(s.tick(900, &f, 1), Some(0));
        assert_eq!(s.tick(3398, &f, 1), Some(2498));
        assert_eq!(s.tick(9000, &f, 1), Some(0));
        assert_eq!(s.stage, 3);
        assert_eq!(s.tick(9100, &f, 1), Some(0));
        assert_eq!(s.tick(9933, &f, 1), None);
        assert!(s.pose.is_none());
        f[0] = pose(2., 6.);
        s.stage = 3;
        s.start = Some(9933);
        s.last = Some(9933);
        assert_eq!(s.tick(9934, &f, 1), Some(0));
        assert_eq!(s.stage, 1);
        assert_eq!(s.last, None);
    }

    fn cue(serial: u64, item: Item, phase: &str, owner: usize, target: usize) -> PhaseEvent {
        PhaseEvent {
            cloud_ms: None,
            anchor: None,
            serial,
            item: Some(item),
            owner,
            target,
            phase: phase.into(),
            cast: None,
            time: 100,
        }
    }

    #[test]
    fn cuts_replace_immediately_and_keep_team_channel_independent() {
        let mut view = ItemView {
            now: 500,
            ..Default::default()
        };
        view.allies[2] = 0b1100;
        let mut c = Cuts::default();
        view.cues.push(cue(1, Item::Banana, "hit", 2, 0));
        c.observe(&view, 2, 1200);
        assert_eq!(c.windows[LEFT], Some((Shot::follow(0), 800)));
        c.observe(&view, 2, 1350);
        assert_eq!(c.windows[LEFT].unwrap().1, 800);
        view.cues.extend([
            cue(2, Item::Magnet, "use", 2, 1),
            cue(3, Item::Ufo, "use", 1, 3),
        ]);
        c.observe(&view, 2, 1351);
        assert_eq!(
            c.windows[LEFT],
            Some((
                Shot {
                    slot: 2,
                    lens: InsetShot::Magnet
                },
                951
            ))
        );
        assert_eq!(c.windows[RIGHT], Some((Shot::follow(3), 951)));
        c.team = true;
        c.results(1400, Some(1));
        c.results(2399, Some(0));
        assert_eq!(c.windows[RIGHT].unwrap().0.slot, 3);
        c.results(2400, Some(0));
        assert_eq!(c.windows[RIGHT], Some((Shot::follow(0), 2400)));
        c.results(4000, Some(1));
        assert_eq!(c.windows[RIGHT].unwrap().0.slot, 0);
        c.observe(&view, 1, 5000);
        assert!(c.windows.iter().all(Option::is_none));
    }

    #[test]
    fn owner_phase_and_team_gates_are_independent() {
        use Item::*;
        let mut v = ItemView::default();
        v.allies[2] = 0b1100;
        for item in [Banana, ForceZone, Mine, WaterMine, Ufo, Barricade] {
            assert_eq!(
                cut(&v, 2, &cue(10, item, "hit", 2, 1)),
                Some((LEFT, Shot::follow(1)))
            );
            assert_eq!(cut(&v, 2, &cue(10, item, "guard", 2, 1)), None);
        }
        assert_eq!(cut(&v, 2, &cue(10, WaterMine, "hit", 2, 2)), None);
        assert_eq!(cut(&v, 2, &cue(10, Ufo, "use", 1, 2)), None);
        assert_eq!(cut(&v, 2, &cue(10, Ufo, "use", 1, 0)), None);
        assert_eq!(
            cut(&v, 2, &cue(10, Ufo, "use", 1, 3)),
            Some((RIGHT, Shot::follow(3)))
        );
        assert_eq!(cut(&v, 2, &cue(10, Magnet, "hit", 2, 1)), None);
    }

    #[test]
    fn missile_only_on_affected_victim_and_spot_uses_matching_cast() {
        let mut v = ItemView::default();
        for phase in ["guard", "warn", "use", "aiming"] {
            assert!(cut(&v, 1, &cue(1, Item::Rocket, phase, 1, 2)).is_none());
        }
        for phase in ["hit", "small"] {
            assert!(matches!(
                cut(&v, 1, &cue(1, Item::Rocket, phase, 1, 2)),
                Some((
                    LEFT,
                    Shot {
                        slot: 2,
                        lens: InsetShot::Gaze { .. }
                    }
                ))
            ));
        }
        assert!(cut(&v, 2, &cue(1, Item::Banana, "hit", 1, 2)).is_none());
        for cast in [7, 8] {
            v.active.push(serde_json::from_value(serde_json::json!({"cast":cast,"item":"WaterBomb","phase":"set","owner":1,"target":1,"at":100,"until":1100,"from":[cast,cast,cast]})).unwrap());
        }
        let mut e = cue(2, Item::WaterBomb, "set", 1, 1);
        e.cast = Some(8);
        assert!(
            matches!(cut(&v,1,&e),Some((LEFT,Shot{lens:InsetShot::Spot{center,..},..})) if center==[8.;3])
        );
        v.active.clear();
        e.anchor = Some([3.; 3]);
        assert!(
            matches!(cut(&v,1,&e),Some((LEFT,Shot{lens:InsetShot::Spot{center,..},..})) if center==[3.;3])
        );
        v.now = 700;
        v.cues.push(e);
        let mut cuts = Cuts::default();
        cuts.observe(&v, 1, 2000);
        assert_eq!(cuts.windows[LEFT].unwrap().1, 1400);
        v.cues.push(cue(3, Item::Banana, "hit", 1, 0));
        cuts.observe(&v, 1, 2000);
        assert_eq!(cuts.serials[LEFT], 3);
        assert_eq!(cuts.windows[LEFT], Some((Shot::follow(0), 1400)));
    }
}
