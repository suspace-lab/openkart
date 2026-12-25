//! Check the simulation inputs for exactly the items reachable in this race.
use super::*;

pub fn radius(name: &str, value: f64) -> Result<(), String> {
    if value.is_finite() && value > 0. {
        Ok(())
    } else {
        Err(format!("invalid {name} radius: {value}"))
    }
}

impl Definition {
    pub fn validate(&self, item: Item) -> Result<(), String> {
        use Item::*;
        let name = item.name();
        let require = |phase| {
            if self.life(phase) == 0 {
                Err(format!("{name}: missing or zero {phase} duration"))
            } else {
                Ok(())
            }
        };
        require("use")?;
        if let Some(kind) = item.flight() {
            ItemFlightState::new(kind, 0., self.use_ms.into(), identity_mat4(), Some([0.; 3]))
                .map_err(|e| format!("{name}: {e} ({} ms)", self.use_ms))?;
        }
        // Clouds are visual obstacles. Ordinary shields and magnets run entirely in Use.
        if !item.cloud() && !matches!(item, Shield | SuperShield | Magnet) {
            require("hit")?;
        }
        if item.ground()
            || item.bomb()
            || item.timer()
            || matches!(item, SuperMagnet | WaterbombFly)
            || item.lockdown()
        {
            require("set")?;
            if !item.cloud() && item != SuperMagnet {
                radius(name, self.radius)?;
            }
        }
        if item.barrier() || item == WaterMine {
            require(if item.barrier() { "active" } else { "explode" })?;
            radius(name, self.blast)?;
        }
        if matches!(item, Devil | NewDevil | Thunderbolt) {
            require("pre")?;
        }
        if item == WaterbombFly || item.lockdown() {
            require("countdown")?;
        }
        match item {
            Talisman => require("escape")?,
            Thunderbolt => require("warn")?,
            SirenShield => require("siren")?,
            _ if item.lockdown() => {
                require("sub")?;
                require("empIgnore")?;
                require("rocketSpecial")?;
                require("empSpecial")?;
            }
            AreaUfo => {
                require("bonus")?;
                require("post")?;
                require("area")?;
                require("guard")?;
                radius(name, self.radius)?;
                radius(name, self.blast)?;
            }
            Ufo => {
                require("headband")?;
                require("bonus")?;
            }
            _ => {}
        }
        if matches!(
            item,
            Talisman | InfectedWaterFly | InfectedBomb | PumpkinBomb | SlotLock | TimeInfectedBomb
        ) {
            require("post")?;
        }
        if item.balloon_rocket() || self.small_ms.is_some() {
            require("small")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_and_required_stages_are_checked_at_load() {
        let mut d = Definition {
            use_ms: 400,
            affect_ms: 500,
            duration: BTreeMap::from([("use", 400), ("hit", 500)]),
            ..Default::default()
        };
        assert!(d.validate(Item::WaterFly).unwrap_err().contains("flight"));
        d.use_ms = 401;
        d.duration.insert("use", 401);
        d.validate(Item::WaterFly).unwrap();
        d.duration.remove("hit");
        d.affect_ms = 0;
        assert!(d.validate(Item::Rocket).unwrap_err().contains("hit"));
        d.validate(Item::Shield).unwrap();
    }

    #[test]
    fn invalid_area_and_blast_radii_are_rejected() {
        let mut d = Definition {
            use_ms: 1000,
            affect_ms: 500,
            duration: BTreeMap::from([("use", 1000), ("hit", 500), ("set", 100), ("explode", 200)]),
            ..Default::default()
        };
        for bad in [0., -1., f64::NAN, f64::INFINITY] {
            d.radius = bad;
            assert!(d.validate(Item::WaterBomb).is_err());
            d.radius = 2.;
            d.blast = bad;
            assert!(d.validate(Item::WaterMine).is_err());
        }
        d.blast = 5.;
        d.validate(Item::WaterMine).unwrap();
    }

    #[test]
    fn unrelated_draw_table_is_not_required() {
        for (team, available) in [(false, "indi2"), (true, "team2")] {
            let read = |table: &str| {
                if table == available {
                    Ok(Draws::list(&["rocket".into()]))
                } else {
                    Err("missing table".into())
                }
            };
            assert!(Draws::for_field(team, read).is_ok());
            assert!(Draws::for_field(!team, read).is_err());
        }
    }
}
