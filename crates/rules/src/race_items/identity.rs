//! Canonical race item names and slot textures, in enum declaration order.
//! Texture IDs can be shared, so they cannot be used to recover an Item.
use serde::{Deserialize, Serialize, Serializer};

macro_rules! items {
    ($($kind:ident => ($name:literal, $slot:literal)),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum Item { $($kind),+ }

        impl Item {
            pub const fn name(self) -> &'static str {
                match self { $(Self::$kind => $name),+ }
            }

            pub fn parse(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$kind),)+ _ => None }
            }

            pub const fn slot_id(self) -> u8 {
                match self { $(Self::$kind => $slot),+ }
            }

            #[cfg(test)]
            const ALL: &'static [Self] = &[$(Self::$kind),+];
        }
    };
}

items! {
    Shield => ("shield", 10),
    Rocket => ("rocket", 7),
    WaterFly => ("waterFly", 4),
    WaterBomb => ("waterBomb", 9),
    Magnet => ("magnet", 5),
    Angel => ("angel", 11),
    Ufo => ("ufo", 3),
    Booster => ("booster", 6),
    BlockRocket => ("blockRocket", 117),
    CandyRocket => ("candyRocket", 102),
    CokeBomb => ("cokeBomb", 20),
    CokeRocket => ("cokeRocket", 30),
    CokeRocketWorldCup => ("cokeRocketWorldCup", 30),
    DeliveryRocket => ("deliveryRocket", 131),
    DinoClawRocket => ("dinoClawRocket", 108),
    DinoEggRocket => ("dinoEggRocket", 107),
    FoxTailRocket => ("foxTailRocket", 126),
    GoldRocket => ("goldRocket", 32),
    GoldShield => ("goldShield", 36),
    HoneyBee => ("honeyBee", 132),
    InfectedBomb => ("infectedBomb", 27),
    InfectedWaterFly => ("infectedWaterFly", 119),
    LionMaskRocket => ("lionMaskRocket", 134),
    LockdownRocket => ("lockdownRocket", 104),
    PantherRocket => ("pantherRocket", 136),
    PrisonBomb => ("prisonBomb", 47),
    ProtectShield => ("protectShield", 81),
    PumpkinBomb => ("pumpkinBomb", 44),
    Siren => ("siren", 24),
    SnowBomb => ("snowBomb", 34),
    SnowWaterFly => ("snowWaterFly", 118),
    Snowman => ("snowman", 112),
    SuperMagnet => ("superMagnet", 103),
    SuperShield => ("superShield", 18),
    Talisman => ("talisman", 137),
    Thunderbolt => ("thunderbolt", 111),
    TigerRocket => ("tigerRocket", 99),
    WaterbombFly => ("waterbombFly", 120),
    GuideRocket => ("guideRocket", 33),
    SirenShield => ("sirenShield", 106),
    AnimalBooster => ("animalBooster", 31),
    Oil => ("oil", 46),
    DarkCloud => ("darkCloud", 1),
    Banana => ("banana", 8),
    BigBanana => ("bigBanana", 85),
    Mine => ("mine", 17),
    WaterMine => ("waterMine", 37),
    DuckMine => ("duckMine", 101),
    GoldEggMine => ("goldEggMine", 83),
    EggMine => ("eggMine", 82),
    SpringMine => ("springMine", 129),
    CogWheelMine => ("cogWheelMine", 130),
    ForceZone => ("forceZone", 25),
    Cloud2 => ("cloud2", 114),
    DarkCloud2 => ("darkCloud2", 115),
    RainbowCloud2 => ("rainbowCloud2", 116),
    TigerGhost => ("tigerGhost", 100),
    Devil => ("devil", 2),
    NewDevil => ("newDevil", 38),
    Emp => ("emp", 12),
    Barricade => ("barricade", 113),
    AbyssBarricade => ("abyssBarricade", 135),
    Scanning => ("scanning", 109),
    SlotLock => ("slotLock", 110),
    TimeBomb => ("timeBomb", 13),
    TimeCokeBomb => ("timeCokeBomb", 21),
    TimeInfectedBomb => ("timeInfectedBomb", 28),
    TimeSnowBomb => ("timeSnowBomb", 35),
    RandomRocket => ("randomRocket", 127),
    Cloud => ("cloud", 0),
    RainbowCloud => ("rainbowCloud", 43),
    AreaUfo => ("areaUfo", 26),
}

impl Item {
    // The timed payload supplies the motion track and escape window.
    pub const fn hit_id(self) -> u32 {
        match self {
            Self::WaterbombFly => 121,
            _ => self.slot_id() as u32,
        }
    }

    pub(super) fn serialize_name<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// Resource packs also contain textures with no playable race item.
pub fn slot_icon(name: &str) -> f64 {
    if let Some(item) = Item::parse(name) {
        return f64::from(item.slot_id());
    }
    let id = match name {
        "teamBooster" => 14,
        "rocket5" => 15,
        "ghost" => 16,
        "rollingBomb" => 19,
        "rollingCokeBomb" => 22,
        "drmad" => 23,
        "rollingInfectedBomb" => 29,
        "goldRocketForBoss" => Item::GoldRocket.slot_id(),
        "straightRocket" => 73,
        "waterBombForBoss" => 74,
        "giantRobot" => 133,
        _ => return -1.,
    };
    f64::from(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_names_round_trip_even_when_textures_are_shared() {
        for &item in Item::ALL {
            assert_eq!(Item::parse(item.name()), Some(item));
            assert_eq!(slot_icon(item.name()), f64::from(item.slot_id()));
            if item != Item::WaterbombFly {
                assert_eq!(item.hit_id(), u32::from(item.slot_id()));
            }
        }
        assert_eq!(Item::CokeRocket.slot_id(), 30);
        assert_eq!(Item::CokeRocketWorldCup.slot_id(), 30);
        assert_eq!(Item::WaterbombFly.slot_id(), 120);
        assert_eq!(Item::WaterbombFly.hit_id(), 121);
    }

    #[test]
    fn extra_pack_textures_do_not_register_gameplay_items() {
        for (name, id) in [
            ("teamBooster", 14.),
            ("rocket5", 15.),
            ("ghost", 16.),
            ("rollingBomb", 19.),
            ("rollingCokeBomb", 22.),
            ("drmad", 23.),
            ("rollingInfectedBomb", 29.),
            ("goldRocketForBoss", 32.),
            ("straightRocket", 73.),
            ("waterBombForBoss", 74.),
            ("giantRobot", 133.),
            ("unknownRocket", -1.),
        ] {
            assert_eq!(Item::parse(name), None);
            assert_eq!(slot_icon(name), id);
        }
    }
}
