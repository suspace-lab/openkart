use super::*;

pub fn zet_air_texture() -> SurfaceTexture {
    SurfaceTexture {
        paths: vec!["effect/zetAir/zetAir.png".into()],
        effect: SurfaceEffect::ZetAir,
        require_unique_source: false,
        size: [128, 128],
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct BoostBlurLayer {
    pub path: &'static str,
    pub argb: u32,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct BoostBlurPlan {
    pub duration_ms: u32,
    pub layers: Vec<BoostBlurLayer>,
}

impl BoostBlurPlan {
    pub fn from_presentation(visual: &Value, duration_ms: f64) -> Result<Option<Self>, String> {
        if visual["boosterBlur"] != true {
            return Ok(None);
        }
        if !duration_ms.is_finite() || duration_ms > f64::from(u32::MAX) {
            return Err("Invalid boost blur duration".into());
        }
        let duration_ms = duration_ms as u32;
        if (1..100).contains(&duration_ms) {
            return Err("Boost blur duration has no capture interval".into());
        }
        let color = if let Some(source) = visual["boostBlurColorSource"].as_str() {
            let parts: Vec<_> = source
                .split_whitespace()
                .map(str::parse::<u8>)
                .collect::<Result<_, _>>()
                .map_err(|_| "Invalid BoostBlurColor A R G B bytes")?;
            u32::from_be_bytes(
                parts
                    .try_into()
                    .map_err(|_| "Expected four BoostBlurColor bytes")?,
            )
        } else {
            u32::MAX
        };
        let mut layers = vec![BoostBlurLayer {
            path: "effect/boosterBlur/blurMask.png",
            argb: u32::MAX,
        }];
        if color != u32::MAX {
            layers.push(BoostBlurLayer {
                path: "effect/boosterBlur/blurMask2.png",
                argb: color,
            });
        }
        Ok(Some(Self {
            duration_ms,
            layers,
        }))
    }

    pub fn binding(&self, allowed: bool) -> Vec<f64> {
        let mut values = vec![f64::from(self.duration_ms), f64::from(allowed)];
        values.extend(self.layers.iter().map(|layer| f64::from(layer.argb)));
        values
    }
}

impl BevyRenderer {
    /// Reserve a distinct view-space source for the speed-driven ZetAir strips.
    pub fn map_race_zet_air_draw(
        &mut self,
        view: u32,
        texture: u32,
    ) -> Result<EffectDraw, RuntimeError> {
        let mut world = self.main_world()?;
        let [draw] = register_surfaces(&mut world, view, &[(SurfaceEffect::ZetAir, texture)])?
            .try_into()
            .map_err(|_| RuntimeError::message("ZetAir draw registration"))?;
        Ok(draw)
    }

    /// Install the player driving row using the normal vehicle preparation stage.
    pub fn map_race_zet_air(
        &mut self,
        view: u32,
        root: u32,
        draw: EffectDraw,
        seed: u32,
    ) -> Result<(), RuntimeError> {
        let mut world = self.main_world()?;
        let random = crate::process_fx::create(&mut world, "random", &[f64::from(seed)], "")?;
        let config = json!([{
            "actor": 0, "pose": 0, "root": root, "lamp": 0, "tail": 0, "lamps": [], "tails": [],
            "driving": {"wind": {"geometry": draw.geometry, "draw": draw.draw, "random": random}},
        }]);
        if let Err(error) = world_scene::vehicle_sources(&mut world, view, &config.to_string()) {
            crate::process_fx::drop_owner(&mut world, random);
            return Err(error);
        }
        world_scene::get_native_model_mut(&mut world, view)
            .unwrap()
            .instance
            .owned_effects
            .push(random);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_uses_authored_argb_and_two_masks_only_for_tinted_vehicles() {
        assert!(BoostBlurPlan::from_presentation(&json!({}), 3300.)
            .unwrap()
            .is_none());
        let visual = json!({"boosterBlur":true,"boostBlurColorSource":"255 19 121 219"});
        let plan = BoostBlurPlan::from_presentation(&visual, 3300.9)
            .unwrap()
            .unwrap();
        assert_eq!(
            plan.binding(true),
            [3300., 1., f64::from(u32::MAX), f64::from(0xff1379db_u32)]
        );
        assert_eq!(plan.layers[1].path, "effect/boosterBlur/blurMask2.png");
        assert!(BoostBlurPlan::from_presentation(&visual, 99.).is_err());
    }
}
