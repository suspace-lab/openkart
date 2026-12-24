//! Ordered pickup conversions for numeric item tables. Ordinary grid pickups
//! use a pre-drawn roll in Bonus::convert and do not consume this sequence.
use super::enchant::{EnchantContext, EnchantRules, GainHook, Tunes};
use crate::wire::by_id;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

type ById<T> = BTreeMap<i32, T>;
type ByTheme<T> = BTreeMap<String, T>;

fn by_theme<T>(wire: &Value, read: impl Fn(&Value) -> T) -> ByTheme<T> {
    wire.as_object()
        .into_iter()
        .flatten()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, value)| (key.clone(), read(value)))
        .collect()
}

#[derive(Clone, Copy)]
pub(crate) struct TransformRule {
    pub(crate) probability: Option<f64>,
    pub(crate) item: i32,
    pub(crate) has_fields: bool,
}

impl TransformRule {
    pub(crate) fn read(wire: &Value) -> Self {
        Self {
            probability: wire["probability"].as_f64(),
            item: wire["item"].as_f64().unwrap_or(0.) as i32,
            has_fields: wire.is_object(),
        }
    }
}

#[derive(Clone, Default, Deserialize)]
#[serde(from = "Value")]
pub(crate) struct Acquisition {
    cloud_themes: ByTheme<ById<TransformRule>>,
    cloud_karts: ById<TransformRule>,
    themes: ById<ByTheme<ById<TransformRule>>>,
    levels: ById<ById<TransformRule>>,
    karts: ById<ById<TransformRule>>,
    animal_boosters: ById<TransformRule>,
}

impl From<Value> for Acquisition {
    fn from(wire: Value) -> Self {
        let clouds = &wire["cloudTransforms"];
        let transforms = &wire["transforms"];
        let rows = |value: &Value| by_id(value, TransformRule::read);
        let themes = |value: &Value| by_theme(value, rows);
        Self {
            cloud_themes: themes(&clouds["themes"]),
            cloud_karts: rows(&clouds["karts"]),
            themes: by_id(&transforms["themes"], themes),
            levels: by_id(&transforms["levels"], rows),
            karts: by_id(&transforms["karts"], rows),
            animal_boosters: rows(&wire["animalBoosters"]),
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Pickup<'a> {
    pub(crate) fixed: bool,
    pub(crate) kart: i32,
    pub(crate) theme: &'a str,
    pub(crate) level: i32,
    pub(crate) tunes: Tunes,
    pub(crate) context: EnchantContext,
}

impl Acquisition {
    pub(crate) fn resolve(
        &self,
        source: i32,
        pickup: Pickup<'_>,
        enchant: &EnchantRules,
        mut draw: impl FnMut(u32) -> Result<u32, u32>,
    ) -> Result<i32, u32> {
        let item = if pickup.fixed {
            source
        } else {
            self.convert(source, pickup, &mut draw)?
        };
        Ok(enchant
            .gain(pickup.tunes, GainHook::Acquire, item, pickup.context, draw)?
            .unwrap_or(item))
    }

    fn convert(
        &self,
        mut item: i32,
        pickup: Pickup<'_>,
        mut draw: impl FnMut(u32) -> Result<u32, u32>,
    ) -> Result<i32, u32> {
        let Pickup {
            kart, theme, level, ..
        } = pickup;
        let mut choose = |rule: Option<&TransformRule>| -> Result<Option<i32>, u32> {
            let Some(rule) = rule else { return Ok(None) };
            let Some(chance) = rule.probability.filter(|p| *p > 0.) else {
                return Ok(None);
            };
            Ok((f64::from(draw(100)?) < chance).then_some(rule.item))
        };

        // Clouds fall back to the kart even when a theme roll misses.
        if item == 0 {
            let themed = self
                .cloud_themes
                .get(theme)
                .and_then(|levels| levels.get(&level));
            item = match choose(themed)? {
                Some(hit) => hit,
                None => choose(self.cloud_karts.get(&kart))?.unwrap_or(item),
            };
        }
        // A course theme shadows the level row even when its roll misses.
        let course = self
            .themes
            .get(&item)
            .and_then(|themes| themes.get(theme))
            .and_then(|levels| levels.get(&level))
            .or_else(|| self.levels.get(&item)?.get(&level));
        if let Some(hit) = choose(course)? {
            item = hit;
        }
        if item == 6 && choose(self.animal_boosters.get(&kart))?.is_some() {
            item = 31;
        }
        let kart_rule = self.karts.get(&item).and_then(|karts| karts.get(&kart));
        Ok(choose(kart_rule)?.unwrap_or(item))
    }
}

#[cfg(test)]
mod tests;
