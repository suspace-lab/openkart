//! One item clock for the whole field. The caller supplies poses, team IDs and
//! button edges. No rendering, network, or AI decisions are made here.
use super::*;
use crate::TICK_MS;
use serde::Deserialize;

macro_rules! items {
    ($($kind:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Hash,Serialize,Deserialize)]
        pub enum Item { $($kind),+ }
        impl Item {
            pub fn name(self) -> &'static str {match self { $(Self::$kind => $name),+ }}
            pub(super) fn parse(name:&str)->Option<Self>{
                match name { $($name => Some(Self::$kind),)+ _=>None }
            }
        }
    }
}
items! {
    Shield=>"shield", Rocket=>"rocket", WaterFly=>"waterFly", WaterBomb=>"waterBomb",
    Magnet=>"magnet", Angel=>"angel", Ufo=>"ufo", Booster=>"booster",
    BlockRocket=>"blockRocket", CandyRocket=>"candyRocket", CokeBomb=>"cokeBomb",
    CokeRocket=>"cokeRocket", CokeRocketWorldCup=>"cokeRocketWorldCup",
    DeliveryRocket=>"deliveryRocket", DinoClawRocket=>"dinoClawRocket",
    DinoEggRocket=>"dinoEggRocket", FoxTailRocket=>"foxTailRocket", GoldRocket=>"goldRocket",
    GoldShield=>"goldShield", HoneyBee=>"honeyBee", InfectedBomb=>"infectedBomb",
    InfectedWaterFly=>"infectedWaterFly", LionMaskRocket=>"lionMaskRocket",
    LockdownRocket=>"lockdownRocket", PantherRocket=>"pantherRocket", PrisonBomb=>"prisonBomb",
    ProtectShield=>"protectShield", PumpkinBomb=>"pumpkinBomb", Siren=>"siren",
    SnowBomb=>"snowBomb", SnowWaterFly=>"snowWaterFly", Snowman=>"snowman",
    SuperMagnet=>"superMagnet", SuperShield=>"superShield", Talisman=>"talisman",
    Thunderbolt=>"thunderbolt", TigerRocket=>"tigerRocket", WaterbombFly=>"waterbombFly",
    GuideRocket=>"guideRocket", SirenShield=>"sirenShield", AnimalBooster=>"animalBooster",
    Oil=>"oil", DarkCloud=>"darkCloud",
    Banana=>"banana",
    BigBanana=>"bigBanana",
    Mine=>"mine",
    WaterMine=>"waterMine",
    DuckMine=>"duckMine",
    GoldEggMine=>"goldEggMine",
    EggMine=>"eggMine",
    SpringMine=>"springMine",
    CogWheelMine=>"cogWheelMine",
    ForceZone=>"forceZone",
    Cloud2=>"cloud2",
    DarkCloud2=>"darkCloud2",
    TigerGhost=>"tigerGhost",
    Devil=>"devil",
    NewDevil=>"newDevil",
    Emp=>"emp",
    Barricade=>"barricade",
    AbyssBarricade=>"abyssBarricade",
    Scanning=>"scanning",
    SlotLock=>"slotLock",
    TimeBomb=>"timeBomb",
    TimeCokeBomb=>"timeCokeBomb",
    TimeInfectedBomb=>"timeInfectedBomb",
    TimeSnowBomb=>"timeSnowBomb",
    RandomRocket=>"randomRocket",

}

impl Item {
    fn defense(self) -> bool {
        matches!(
            self,
            Self::Shield | Self::Angel | Self::GoldShield | Self::SuperShield | Self::ProtectShield
        )
    }
    fn siren(self) -> bool {
        matches!(self, Self::Siren | Self::SirenShield)
    }
    fn magnet(self) -> bool {
        matches!(self, Self::Magnet | Self::SuperMagnet)
    }
    pub(super) fn booster(self) -> bool {
        matches!(self, Self::Booster | Self::AnimalBooster)
    }
    pub(super) fn timer(self) -> bool {
        self.name().starts_with("time")
    }
    pub(crate) fn bomb(self) -> bool {
        self.name().ends_with("Bomb") && !self.timer()
    }
    pub(crate) fn barrier(self) -> bool {
        matches!(self, Self::Barricade | Self::AbyssBarricade)
    }
    pub(super) fn cloud(self) -> bool {
        matches!(self, Self::Cloud2 | Self::DarkCloud2 | Self::DarkCloud)
    }
    fn mine(self) -> bool {
        self == Self::Mine || self.name().ends_with("Mine")
    }
    pub(super) fn ground(self) -> bool {
        self.mine()
            || self.cloud()
            || self.barrier()
            || matches!(
                self,
                Self::Oil | Self::ForceZone | Self::Banana | Self::BigBanana
            )
    }
    fn allies(self) -> bool {
        matches!(self, Self::Angel | Self::Emp | Self::Scanning)
    }
    fn curse(self) -> bool {
        matches!(self, Self::Devil | Self::NewDevil | Self::SlotLock)
    }
    fn fly(self) -> bool {
        self.name().ends_with("Fly") || self == Self::HoneyBee
    }
    fn aimed(self) -> bool {
        self.magnet()
            || self == Self::Snowman
            || (self.flight() == Some(FlightKind::Rocket)
                && !matches!(self, Self::GuideRocket | Self::RandomRocket))
    }
    fn destination(
        self,
        owner: usize,
        field: &[Racer],
    ) -> Result<Option<(usize, f64)>, &'static str> {
        if self.bomb() {
            Ok(Some((owner, 200.)))
        } else if self.barrier() {
            let (index, _) = Racer::leader(field).ok_or("Missing active race leader")?;
            Ok(Some((index, 70.)))
        } else {
            Ok(None)
        }
    }
    pub(super) fn flight(self) -> Option<FlightKind> {
        if self.bomb() {
            Some(FlightKind::WaterBomb)
        } else if self.fly() {
            Some(FlightKind::WaterFly)
        } else if self.name().ends_with("Rocket")
            || matches!(self, Self::Rocket | Self::CokeRocketWorldCup)
        {
            Some(FlightKind::Rocket)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Outcome {
    Pickup(u32),
    Cast,
    Hit,
    Blocked,
    Miss,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct ItemEvent {
    pub id: u64,
    pub owner: u8,
    pub target: u8,
    pub item: Item,
    pub outcome: Outcome,
    pub cast: Option<u64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize)]
pub struct Inventory {
    pub(super) aim: Aim,
    pub slot: Option<Item>,
    reserve: [Option<Item>; 2],
    pub shield_until: u64,
    pub hit_until: u64,
    immune_until: u64,
    locked_until: u64,
    pub(super) scan_until: u64,
    invisible_until: u64,
    emp_until: u64,
    pub(super) balloon_ready: u64,
    pub(super) pop_until: u64,
}
impl Inventory {
    fn count(&self) -> usize {
        usize::from(self.slot.is_some()) + self.reserve.iter().flatten().count()
    }
    fn add(&mut self, item: Item, capacity: usize) -> bool {
        let n = self.count();
        if n >= capacity.clamp(1, 3) {
            return false;
        }
        if n == 0 {
            self.slot = Some(item)
        } else {
            self.reserve[n - 1] = Some(item)
        }
        true
    }
    fn pop(&mut self) {
        self.slot = self.reserve[0];
        self.reserve = [self.reserve[1], None];
    }
    pub(crate) fn names(&self) -> impl Iterator<Item = &'static str> + '_ {
        [self.slot, self.reserve[0], self.reserve[1]]
            .into_iter()
            .flatten()
            .map(Item::name)
    }
    pub(crate) fn hud(&self, step: u64) -> ([f64; 3], [bool; 3]) {
        let slots = [self.slot, self.reserve[0], self.reserve[1]]
            .map(|s| s.map_or(-1., |i| slot_icon(i.name())));
        (
            slots,
            slots.map(|s| s >= 0. && (self.locked_until > step || self.hit_until > step)),
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ItemState {
    pub cars: Vec<Inventory>,
    pub ready: Vec<u64>,
    pub rng: u32,
    pub events: Vec<ItemEvent>,
    pub last_resolved: Option<u64>,
    pub(crate) casts: Vec<Cast>,
    pub(super) cues: Vec<Cue>,
    serial: u64,
    pub(super) now: u32,
    pub(super) step: u64,
    offset: usize,
    pub(super) allies: [u8; 8],
    pub(super) capacity: [u8; 8],
    pub(super) awards: u32,
    pub(super) doubles: u32,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Cue {
    pub serial: u64,
    pub cast: Option<u64>,
    pub time: u32,
    pub owner: usize,
    pub target: usize,
    pub item: Item,
    pub phase: String,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) enum Aim {
    #[default]
    Idle,
    Seeking,
    Locked(usize),
}

pub(crate) struct Racer {
    pub slot: u8,
    pub team: Option<u8>,
    pub pos: Point,
    pub anchor: [f64; 16],
    pub distance: f64,
    pub active: bool,
    pub pressed: bool,
    pub held: bool,
    pub cancel: bool,
    pub parameters: crate::host::session::ItemParameters,
    pub balloon: Option<(u32, u32)>,
}
impl Racer {
    pub(super) fn leader(field: &[Self]) -> Option<(usize, &Self)> {
        field
            .iter()
            .enumerate()
            .filter(|(_, p)| p.active)
            .max_by(|(_, a), (_, b)| a.distance.total_cmp(&b.distance).then(b.slot.cmp(&a.slot)))
    }

    pub(crate) fn opponent(&self, other: &Self) -> bool {
        self.slot != other.slot && other.active && (self.team.is_none() || self.team != other.team)
    }
}
#[derive(Debug)]
pub(crate) enum Action {
    Boost(usize, u32),
    Pull(usize, Point),
    Impact(usize),
    Balloon(usize, bool),
}

pub(crate) fn steps(ms: u32) -> u64 {
    u64::from(ms.div_ceil(TICK_MS))
}

fn target(item: Item, i: usize, field: &[Racer], state: &mut ItemState) -> Option<usize> {
    let car = &field[i];
    if item.defense()
        || item.booster()
        || item.bomb()
        || item.siren()
        || item.ground()
        || item.timer()
        || item.allies()
        || item.curse()
        || item == Item::TigerGhost
    {
        return Some(i);
    }
    let visible = |j: usize| state.cars[j].invisible_until <= state.step;
    if matches!(item, Item::Ufo | Item::GuideRocket | Item::Talisman) {
        return Racer::leader(field)
            .filter(|(j, p)| car.opponent(p) && visible(*j))
            .map(|(j, _)| j);
    }
    let others = field
        .iter()
        .enumerate()
        .filter(|(j, p)| car.opponent(p) && visible(*j));
    if item == Item::RandomRocket {
        let options = others
            .filter(|(_, p)| p.distance > car.distance)
            .collect::<Vec<_>>();
        if options.is_empty() {
            return None;
        }
        return Some(options[roll(&mut state.rng, options.len() as u32) as usize].0);
    }
    if item.fly() || item == Item::Thunderbolt {
        return others
            .filter(|(_, p)| p.distance > car.distance)
            .min_by(|(_, a), (_, b)| a.distance.total_cmp(&b.distance).then(a.slot.cmp(&b.slot)))
            .map(|(j, _)| j);
    }
    let mut body = [0.; 15];
    body[0..3].copy_from_slice(&car.pos);
    let m = place_world_matrix(car.anchor);
    body[9..12].copy_from_slice(&m[0..3]);
    for a in 0..3 {
        body[12 + a] = -m[4 + a];
    }
    let aim = openkart_rules::magnet::MagnetBody::from_words(&body);
    others
        .map(|(j, p)| (j, aim.aim(p.pos), diff(p.pos, car.pos)))
        .filter(|(_, score, _)| *score < 1.)
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)))
        .map(|r| r.0)
}

impl ItemState {
    pub(crate) fn new(n: usize, boxes: usize, seed: u32) -> Self {
        Self {
            cars: vec![Inventory::default(); n],
            ready: vec![0; boxes],
            rng: seed,
            ..Default::default()
        }
    }
    pub fn flights(&self) -> impl Iterator<Item = (u64, usize, usize, u64)> + '_ {
        self.casts.iter().filter(|c| !c.hit).map(|c| {
            (
                c.id,
                c.owner,
                c.target,
                self.step + steps(c.impact.saturating_sub(self.now)),
            )
        })
    }
    pub(crate) fn checksum(&self, step: u32) -> Result<u64, String> {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        step.hash(&mut hash);
        serde_json::to_vec(self)
            .map_err(|e| e.to_string())?
            .hash(&mut hash);
        Ok(hash.finish())
    }
    fn emit(
        &mut self,
        owner: &Racer,
        target: &Racer,
        item: Item,
        outcome: Outcome,
        cast: Option<u64>,
    ) -> u64 {
        let id = (self.step << 32) | (self.offset + self.events.len()) as u64;
        self.events.push(ItemEvent {
            id,
            owner: owner.slot,
            target: target.slot,
            item,
            outcome,
            cast,
        });
        id
    }
    fn sound(&mut self, item: Item, phase: &str, owner: usize, target: usize) {
        self.cue(item, phase, owner, target, self.now, None);
    }
    fn cue(
        &mut self,
        item: Item,
        phase: &str,
        owner: usize,
        target: usize,
        time: u32,
        cast: Option<u64>,
    ) {
        self.serial += 1;
        self.cues.push(Cue {
            serial: self.serial,
            time,
            cast,
            owner,
            target,
            item,
            phase: phase.into(),
        });
    }
    fn reward(&mut self, who: usize, car: &Racer, entry: Option<&(String, u32)>) {
        if let Some((name, chance)) = entry {
            if roll(&mut self.rng, 100) < *chance
                && self.cars[who].add(Item::parse(name).unwrap(), car.parameters.capacity)
            {
                self.awards += 1;
            }
        }
    }
    /// Resolve simultaneous pickup claims before consuming any queued item.
    pub(crate) fn tick(
        &mut self,
        bank: &RaceItems,
        field: &[Racer],
        now: u32,
        step: u64,
        offset: usize,
        mut sample: impl FnMut(usize, f64) -> Result<Point, &'static str>,
    ) -> Result<Vec<Action>, &'static str> {
        if step < self.step {
            return Err("Item clock moved backwards");
        }
        // Several desktop revisions can fall in one 16 ms interval. Continue its
        // sequence, reserving the grid's existing gate and contact prefix.
        self.offset = if self.step == step {
            offset.max(self.offset + self.events.len())
        } else {
            offset
        };
        self.now = now;
        self.step = step;
        self.events.clear();
        self.cues.retain(|cue| now.saturating_sub(cue.time) <= 500);
        let mut actions = Vec::new();
        let mut picked = [false; 8];
        for (i, c) in self.cars.iter_mut().enumerate() {
            self.capacity[i] = field[i].parameters.capacity.clamp(1, 3) as u8;
            self.allies[i] = field.iter().enumerate().fold(0, |mask, (j, p)| {
                let allied = i == j || (p.team.is_some() && p.team == field[i].team);
                mask | (u8::from(allied) << j)
            });
            if c.hit_until <= step || !field[i].active {
                c.hit_until = 0;
            }
            if c.shield_until <= step {
                c.shield_until = 0;
            }
        }
        for (j, b) in bank.cubes.iter().enumerate() {
            if self.ready[j] > step {
                continue;
            }
            let winner = field
                .iter()
                .enumerate()
                .filter(|(i, p)| {
                    !picked[*i] && p.active && self.cars[*i].count() < p.parameters.capacity
                })
                .map(|(i, p)| (i, diff(p.pos, b.pos)))
                .filter(|(_, d)| *d <= bank.radius.powi(2))
                .min_by(|(i, a), (k, b)| a.total_cmp(b).then(field[*i].slot.cmp(&field[*k].slot)));
            if let Some((i, _)) = winner {
                let (name, chance) = bank.draws.choose(&mut self.rng, field, &field[i]);
                let selected = bank
                    .bonuses
                    .get(&bank.karts[i])
                    .map_or_else(|| name.to_owned(), |b| b.convert(name, chance));
                let item = Item::parse(&selected).ok_or("Unknown drawn item")?;
                picked[i] = true;
                self.cars[i].add(item, field[i].parameters.capacity);
                self.ready[j] = step + steps(bank.cube_ms);
                self.emit(&field[i], &field[i], item, Outcome::Pickup(j as u32), None);
                self.sound(item, "eaten", i, i);
            }
        }
        for (i, car) in field.iter().enumerate() {
            let Some(item) = self.cars[i].slot else {
                continue;
            };
            let previous = std::mem::take(&mut self.cars[i].aim);
            if !car.active
                || car.cancel
                || self.cars[i].locked_until > step
                || self.cars[i].hit_until > step
            {
                continue;
            }
            if previous == Aim::Idle && (!car.pressed || picked[i]) {
                continue;
            }
            if item.aimed() && car.held {
                let lock = target(item, i, field, self);
                let aim = lock.map_or(Aim::Seeking, Aim::Locked);
                if previous == Aim::Idle {
                    self.sound(item, "aiming", i, i);
                }
                if previous != aim && lock.is_some() {
                    self.sound(item, "inrange", i, i);
                }
                self.cars[i].aim = aim;
                continue;
            }
            let Some(j) = target(item, i, field, self) else {
                if item.aimed()
                    && !self
                        .cues
                        .iter()
                        .any(|c| c.phase == "misfire" && c.owner == i)
                {
                    self.sound(item, "misfire", i, i);
                }
                // Leave the aimed item available and bring the next slot forward.
                if self.cars[i].count() > 1 {
                    self.cars[i].pop();
                    self.cars[i].add(item, car.parameters.capacity);
                }
                continue;
            };
            let destination = item
                .destination(i, field)?
                .map(|(owner, ahead)| sample(owner, ahead))
                .transpose()?;
            if item.aimed() {
                self.sound(item, "ontarget", i, i);
            }
            self.cars[i].pop();
            let bonus = bank.bonuses.get(&bank.karts[i]);
            let chance = roll(&mut self.rng, 100);
            let double = bonus.is_some_and(|b| match item {
                Item::Rocket => b.applies("useTwoRocket", chance),
                Item::GoldRocket => b.applies("useTwoGoldRocket", chance),
                _ => false,
            });
            self.doubles += u32::from(double);
            self.reward(i, car, bonus.and_then(|b| b.firing.get(item.name())));
            if item.booster() {
                let id = self.emit(car, car, item, Outcome::Cast, None);
                self.cue(item, "use", i, i, now, Some(id));
                actions.push(Action::Boost(
                    i,
                    if item == Item::AnimalBooster {
                        car.parameters.animal_ms
                    } else {
                        car.parameters.boost_ms
                    },
                ));
                continue;
            }
            let d = bank
                .defs
                .get(item.name())
                .ok_or("Missing active item definition")?;
            if item == Item::SuperShield || item.siren() {
                actions.push(Action::Boost(i, d.use_ms + d.life("siren")));
            }
            let targets: Vec<_> = match item {
                _ if item.curse() => field
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| car.opponent(p))
                    .map(|(k, _)| k)
                    .collect(),
                _ if item.allies() => field
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.active && !car.opponent(p))
                    .map(|(k, _)| k)
                    .collect(),
                Item::Thunderbolt => field
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| car.opponent(p) && p.distance > car.distance)
                    .map(|(k, _)| k)
                    .collect(),
                _ => vec![j; 1 + usize::from(double)],
            };
            for (shot, k) in targets.into_iter().enumerate() {
                let id = self.emit(car, &field[k], item, Outcome::Cast, None);
                let start = now + if double && shot == 1 { 150 } else { 0 };
                let impact = start + d.use_ms;
                let mut dest = destination;
                if item.ground() && !item.barrier() {
                    dest = Some(std::array::from_fn(|a| {
                        car.anchor[12 + a] + car.anchor[4 + a] * 2.
                    }));
                }
                if item.defense() || item == Item::SirenShield || item == Item::SuperMagnet {
                    let until = step + steps(d.use_ms + d.affect_ms.max(d.life("siren")));
                    if matches!(
                        item,
                        Item::Shield | Item::SuperShield | Item::SuperMagnet | Item::SirenShield
                    ) {
                        self.cars[i].shield_until = until;
                    } else {
                        self.cars[k].immune_until = self.cars[k].immune_until.max(until);
                    }
                }
                let flight = item
                    .flight()
                    .map(|kind| {
                        ItemFlightState::new(kind, start.into(), d.use_ms.into(), car.anchor, dest)
                    })
                    .transpose()?;
                let from = dest
                    .filter(|_| item.bomb() || item.ground())
                    .map_or(car.pos, |[x, y, z]| [x, z, -y]);
                self.casts.push(Cast {
                    id,
                    owner: i,
                    target: k,
                    from,
                    start,
                    impact,
                    end: impact + d.affect_ms,
                    name: item.name().into(),
                    phase: "hit",
                    hit: false,
                    flight,
                    warned: false,
                    // An area effect has one launch shared by all targets.
                    launched: shot != 0 && !double,
                    contacts: 0,
                    impact_anchor: None,
                });
                if item.magnet() {
                    self.reward(
                        k,
                        &field[k],
                        bank.bonuses
                            .get(&bank.karts[k])
                            .and_then(|b| b.fired.get(item.name())),
                    );
                }
            }
        }
        let mut queue = std::mem::take(&mut self.casts);
        for mut cast in queue.drain(..) {
            self.advance_cast(bank, field, &mut cast, &mut actions);
            if !cast.hit || cast.end > now {
                self.casts.push(cast);
            }
        }
        for c in &mut self.casts {
            // Impact indices refer to this frame's append order. Expire the
            // graphic in place even if the shield followed its attacker.
            if matches!(c.name.as_str(), "shield" | "superShield")
                && self.cars[c.owner].shield_until == 0
            {
                c.impact = now;
                c.end = now;
                c.hit = true;
            }
        }
        Ok(actions)
    }
}

impl ItemState {
    fn advance_cast(
        &mut self,
        bank: &RaceItems,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
    ) {
        let now = self.now;
        let item = Item::parse(&c.name).unwrap();
        let d = &bank.defs[&c.name];
        let (i, j) = (c.owner, c.target);
        if now < c.start {
            return;
        }
        if !c.hit {
            if !c.launched {
                self.cue(item, "use", i, j, c.start, Some(c.id));
                c.launched = true;
            }
            if audio::should_warn(c, now) {
                c.warned = true;
                self.sound(item, "warn", i, j);
            }
            if let Some(f) = &mut c.flight {
                f.update(now.into(), &field[i].anchor, Some(&field[j].anchor));
            }
            if item.magnet() && now < c.impact && field[i].active && field[j].active {
                let p = field[i].pos;
                let q = field[j].pos;
                let len = diff(p, q).sqrt();
                if len > 1. {
                    actions.push(Action::Pull(
                        i,
                        std::array::from_fn(|a| (q[a] - p[a]) / len * len.min(65.)),
                    ));
                }
            }
            if item == Item::Siren {
                self.contact(bank, field, c, actions);
            }
            if now < c.impact {
                return;
            }
            self.last_resolved = Some(self.last_resolved.map_or(c.id, |v| v.max(c.id)));
            c.hit = true;
            c.flight = None;
            if item == Item::Emp || item == Item::Scanning || item == Item::TigerGhost {
                let until = self.step + steps(d.affect_ms);
                match item {
                    Item::Scanning => self.cars[j].scan_until = until,
                    Item::TigerGhost => self.cars[j].invisible_until = until,
                    Item::Emp => {
                        self.cars[j].emp_until = until;
                        for prev in &mut self.casts {
                            if prev.target == j && prev.name == "ufo" {
                                prev.end = now;
                                prev.impact = now;
                                prev.hit = true;
                            }
                        }
                    }
                    _ => unreachable!(),
                }
                self.hit(bank, field, c, actions, "hit");
                return;
            }
            if item.defense() {
                self.phase(c, "hit", d.affect_ms);
                return;
            }
            if matches!(item, Item::Magnet | Item::Siren) {
                c.end = now;
                return;
            }
            if matches!(item, Item::Devil | Item::NewDevil) {
                self.phase(c, "pre", d.life("pre"));
            } else if item == Item::SirenShield {
                self.phase(c, "siren", d.life("siren"));
            } else if item == Item::Thunderbolt {
                self.phase(c, "warn", d.life("warn"));
            } else if item == Item::WaterbombFly || item == Item::LockdownRocket {
                if self.blocked(field, c, item, bank) {
                    return;
                }
                self.phase(c, "countdown", d.life("countdown"));
            } else if item.bomb() || item.ground() || item.timer() || item == Item::SuperMagnet {
                if item.timer() {
                    c.from = field[i].pos;
                }
                self.phase(c, "set", d.life("set"));
            } else {
                if !self.blocked(field, c, item, bank) {
                    self.hit(bank, field, c, actions, "hit");
                }
                return;
            }
        }
        if c.phase == "warn" && now >= c.end {
            self.phase(c, "pre", d.life("pre"));
        }
        if c.phase == "pre" && now >= c.end {
            if !self.blocked(field, c, item, bank) {
                self.hit(bank, field, c, actions, "hit");
            }
            return;
        }
        if c.phase == "countdown" && now >= c.end {
            c.from = field[j].pos;
            self.phase(c, "set", d.life("set"));
        }
        if c.phase == "set" && item == Item::SuperMagnet && now >= c.end {
            if !self.blocked(field, c, item, bank) {
                self.hit(bank, field, c, actions, "hit");
            }
            return;
        }
        if c.phase == "set" && item.barrier() && now >= c.end {
            self.phase(c, "active", d.life("active"));
        }
        if c.phase == "set"
            && item == Item::WaterMine
            && now < c.end
            && field
                .iter()
                .enumerate()
                .any(|(k, p)| k != i && p.active && diff(p.pos, c.from) <= d.radius * d.radius)
        {
            self.phase(c, "explode", d.life("explode"));
        }
        let armed = match c.phase {
            "set" => {
                !item.cloud()
                    && !item.barrier()
                    && !matches!(item, Item::SuperMagnet | Item::WaterMine)
            }
            "active" | "explode" | "siren" => true,
            _ => false,
        };
        if armed && now < c.end {
            self.contact(bank, field, c, actions);
        }
        if now >= c.end {
            let after = match c.phase {
                "hit" | "small" | "escape" | "bonus" | "headband" if d.life("post") > 0 => {
                    Some("post")
                }
                "hit" | "set" | "active" | "explode" if d.life("disappear") > 0 => {
                    Some("disappear")
                }
                _ => None,
            };
            if let Some(phase) = after {
                self.phase(c, phase, d.life(phase));
                c.impact_anchor = None;
            }
        }
    }
    fn phase(&mut self, c: &mut Cast, phase: &'static str, life: u32) {
        c.phase = phase;
        c.impact = self.now;
        c.end = self.now + life;
        if life > 0 {
            self.sound(Item::parse(&c.name).unwrap(), phase, c.owner, c.target);
        }
    }
    fn contact(
        &mut self,
        bank: &RaceItems,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
    ) {
        let item = Item::parse(&c.name).unwrap();
        let d = &bank.defs[&c.name];
        let owner = &field[c.owner];
        let center = if item.siren() { owner.pos } else { c.from };
        let radius = if item.siren() {
            2.5
        } else if matches!(c.phase, "active" | "explode") {
            d.blast
        } else {
            d.radius
        };
        for (k, p) in field.iter().enumerate() {
            if !p.active
                || (item.ground() && k == c.owner && c.phase == "set")
                || c.contacts & (1 << k) != 0
                || (item.siren() && !owner.opponent(p))
                || diff(p.pos, center) > radius * radius
            {
                continue;
            }
            c.contacts |= 1 << k;
            let mut hit = c.clone();
            hit.hit = true;
            hit.target = k;
            if !self.blocked(field, &mut hit, item, bank) {
                let phase = if item == Item::LockdownRocket && k != c.target {
                    "sub"
                } else {
                    "hit"
                };
                self.hit(bank, field, &mut hit, actions, phase);
            }
            if hit.end > self.now {
                self.casts.push(hit);
            }
            if item.ground() && c.phase == "set" {
                c.end = self.now;
                break;
            }
        }
    }
    fn blocked(&mut self, field: &[Racer], c: &mut Cast, item: Item, bank: &RaceItems) -> bool {
        let target = &field[c.target];
        let inv = &mut self.cars[c.target];
        let bonus = bank.bonuses.get(&bank.karts[c.target]);
        let resist = bonus.is_some_and(|b| b.resists(&c.name, roll(&mut self.rng, 100)));
        if (item.mine() || item == Item::ForceZone)
            && bonus.is_some_and(|b| {
                b.applies(
                    if item.mine() {
                        "eatMine"
                    } else {
                        "eatForceZone"
                    },
                    roll(&mut self.rng, 100),
                )
            })
        {
            self.emit(&field[c.owner], target, item, Outcome::Blocked, Some(c.id));
            let gear = &bank.gear[c.target];
            let p = if item.mine() {
                gear.lucci_mine
            } else {
                gear.lucci_force_zone
            };
            let phase = if roll(&mut self.rng, 100) < p {
                self.awards += 1;
                "eatBonus"
            } else {
                "eat"
            };
            self.phase(c, phase, bank.defs[&c.name].life(phase));
            return true;
        }
        let shield = shield_blocks(inv.shield_until, self.step) && item != Item::Ufo;
        let immune =
            inv.immune_until > self.step || (item == Item::Ufo && inv.emp_until > self.step);
        let outcome = if !target.active {
            Outcome::Miss
        } else if immune || shield || resist {
            Outcome::Blocked
        } else if inv.hit_until > self.step {
            Outcome::Miss
        } else {
            return false;
        };
        self.emit(&field[c.owner], target, item, outcome, Some(c.id));
        if outcome == Outcome::Blocked {
            if shield && !immune && !resist {
                self.cars[c.target].shield_until = 0;
            }
            let d = &bank.defs[&c.name];
            let phase = if item == Item::LockdownRocket && c.phase == "set" {
                if shield {
                    "empShield"
                } else {
                    "empIgnore"
                }
            } else if matches!(item, Item::Devil | Item::NewDevil) && resist {
                "escape"
            } else if d.life("special") > 0 && (immune || resist || d.life("guard") == 0) {
                "special"
            } else {
                "guard"
            };
            self.phase(c, phase, d.life(phase).max(500));
        } else {
            c.end = self.now;
        }
        true
    }
    fn hit(
        &mut self,
        bank: &RaceItems,
        field: &[Racer],
        c: &mut Cast,
        actions: &mut Vec<Action>,
        mut phase: &'static str,
    ) {
        let item = Item::parse(&c.name).unwrap();
        let d = &bank.defs[&c.name];
        let j = c.target;
        let target = &field[j];
        let b = bank.bonuses.get(&bank.karts[j]);
        let (bonus_roll, gear) = impact_rolls(&mut self.rng);
        if item == Item::Ufo {
            let accessory = &bank.gear[j];
            if gear < accessory.headband {
                phase = "headband";
            } else if bonus_roll < accessory.lucci_ufo {
                phase = "bonus";
                self.awards += 1;
            }
        }
        if matches!(item, Item::WaterFly | Item::WaterBomb)
            && b.is_some_and(|b| b.applies("waterAngel", gear))
        {
            phase = "escape";
        }
        if matches!(item, Item::Rocket | Item::GuideRocket)
            && self.cars[j].balloon_ready <= self.step
        {
            if let Some((prob, effect)) = target.balloon.filter(|(p, _)| *p > 0) {
                if gear < prob || effect == 1 {
                    self.cars[j].pop_until = self.step + steps(bank.balloon_lives[0]);
                    self.cars[j].balloon_ready = self.step + steps(bank.balloon_lives.iter().sum());
                    actions.push(Action::Balloon(j, gear < prob));
                }
                if gear < prob {
                    phase = "small";
                }
            }
        }
        let life = match phase {
            "small" => d.small_ms.unwrap_or(d.affect_ms),
            "escape" => d.affect_ms.min(600),
            "sub" | "bonus" | "headband" => d.life(phase),
            _ => d.affect_ms,
        };
        self.phase(c, phase, life);
        if matches!(
            item,
            Item::Talisman
                | Item::InfectedWaterFly
                | Item::InfectedBomb
                | Item::PumpkinBomb
                | Item::SlotLock
                | Item::TimeInfectedBomb
        ) {
            self.cars[j].locked_until = self.step + steps(life + d.life("post"));
        }
        if motion::stuns(item.name()) && phase != "sub" {
            self.cars[j].hit_until = self.step + steps(life);
            c.impact_anchor = Some(target.anchor);
        }
        self.reward(j, target, b.and_then(|v| v.fired.get(&c.name)));
        self.emit(&field[c.owner], target, item, Outcome::Hit, Some(c.id));
        actions.push(Action::Impact(self.casts.len()));
    }
}

impl ItemState {
    pub(crate) fn release_finished(&mut self, now: u32) {
        for c in &self.casts {
            if c.hit && c.impact_anchor.is_some() && c.end <= now {
                self.cars[c.target].hit_until = 0;
            }
        }
    }
}
