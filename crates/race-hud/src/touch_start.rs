//! Evaluates the four layers of the original touch start animation.
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
#[serde(try_from = "Source")]
pub struct StartArtwork {
    layers: Layers,
}

#[derive(Deserialize)]
struct Source {
    layers: Layers,
}

impl TryFrom<Source> for StartArtwork {
    type Error = &'static str;

    fn try_from(source: Source) -> Result<Self, Self::Error> {
        let artwork = Self {
            layers: source.layers,
        };
        artwork.validate()?;
        Ok(artwork)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Layers {
    base: Layer,
    glow: Layer,
    ring: Layer,
    text: Layer,
}

#[derive(Deserialize)]
struct Layer {
    width: f64,
    y: f64,
    animation: Animation,
}

#[derive(Deserialize)]
struct Animation {
    delay: f64,
    duration: f64,
    curves: Vec<Curve>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Curve {
    enabled: bool,
    keys: Vec<Key>,
    apply_type: u32,
    value_scale: f64,
    from_color: [f64; 4],
    to_color: [f64; 4],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Key {
    time: f64,
    value: f64,
    in_slope: f64,
    out_slope: f64,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Paint {
    pub width_percent: f64,
    pub top_percent: f64,
    pub opacity: f64,
    pub rotation_deg: f64,
    pub scale: f64,
}

impl StartArtwork {
    fn ordered(&self) -> [&Layer; 4] {
        [
            &self.layers.base,
            &self.layers.glow,
            &self.layers.ring,
            &self.layers.text,
        ]
    }

    fn validate(&self) -> Result<(), &'static str> {
        if self.ordered().iter().any(|layer| {
            let animation = &layer.animation;
            ![layer.width, layer.y, animation.delay, animation.duration]
                .iter()
                .all(|n| n.is_finite())
                || layer.width <= 0.
                || animation.duration <= 0.
                || animation
                    .curves
                    .iter()
                    .any(|curve| curve.enabled && !curve.valid())
        }) {
            return Err("Invalid touch start artwork");
        }
        Ok(())
    }

    /// Draw order is base, glow, ring, text, matching the mounted artwork.
    pub fn sample(&self, seconds: f64) -> [Paint; 4] {
        self.ordered().map(|layer| layer.sample(seconds))
    }
}

impl Layer {
    fn sample(&self, seconds: f64) -> Paint {
        let animation = &self.animation;
        let started = seconds >= animation.delay;
        let time = ((seconds - animation.delay) / animation.duration).clamp(0., 1.);
        let mut out = Paint {
            width_percent: self.width * 100.,
            top_percent: 50. + self.y * 100.,
            opacity: f64::from(started),
            rotation_deg: 0.,
            scale: 1.,
        };
        for curve in animation.curves.iter().filter(|curve| curve.enabled) {
            let value = curve.value(time);
            match curve.apply_type {
                3 => out.scale = 1. + curve.value_scale * value,
                4 if started => {
                    let alpha = curve.from_color[3];
                    out.opacity = (alpha + (curve.to_color[3] - alpha) * value).clamp(0., 1.);
                }
                2 => out.rotation_deg = -curve.value_scale * value,
                _ => {}
            }
        }
        out
    }
}

impl Curve {
    fn valid(&self) -> bool {
        !self.keys.is_empty()
            && self.value_scale.is_finite()
            && self
                .from_color
                .iter()
                .chain(&self.to_color)
                .all(|value| value.is_finite())
            && self.keys.iter().all(|key| {
                [key.time, key.value, key.in_slope, key.out_slope]
                    .iter()
                    .all(|value| value.is_finite())
            })
            && self.keys.windows(2).all(|keys| keys[0].time < keys[1].time)
    }

    fn value(&self, time: f64) -> f64 {
        if time <= self.keys[0].time {
            return self.keys[0].value;
        }
        if let Some(keys) = self.keys.windows(2).find(|keys| time <= keys[1].time) {
            let (a, b) = (&keys[0], &keys[1]);
            let distance = b.time - a.time;
            let u = (time - a.time) / distance;
            let square = u * u;
            let cube = square * u;
            return (2. * cube - 3. * square + 1.) * a.value
                + (cube - 2. * square + u) * distance * a.out_slope
                + (-2. * cube + 3. * square) * b.value
                + (cube - square) * distance * b.in_slope;
        }
        self.keys.last().expect("validated touch start curve").value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn source() -> serde_json::Value {
        let keys = [
            json!({"time":0,"value":0,"inSlope":0,"outSlope":2}),
            json!({"time":1,"value":1,"inSlope":0,"outSlope":0}),
        ];
        let curve = |enabled, apply_type, value_scale| {
            json!({
                "enabled":enabled,"applyType":apply_type,"valueScale":value_scale,
                "keys":keys,"fromColor":[0,0,0,0.1],"toColor":[0,0,0,0.9],
            })
        };
        let layer = |width, y, delay, duration, rotate| {
            json!({
                "width":width,"y":y,"animation":{"delay":delay,"duration":duration,
                    "curves":[curve(true,3,2),curve(true,4,1),curve(rotate,2,90)]
                }
            })
        };
        json!({"layers":{
            "base":layer(1.4,0.,0.43,2.,false),
            "glow":layer(1.2,0.,0.5,1.,true),
            "ring":layer(1.,0.01,0.5,0.55,false),
            "text":layer(0.7,-0.014,0.58,2.,false),
        }})
    }

    #[test]
    fn samples_all_four_layers_with_original_delay_hermite_and_sign_conventions() {
        let art = serde_json::from_value::<StartArtwork>(source()).unwrap();
        let [base, glow, ring, text] = art.sample(0.49);
        assert!(base.opacity > 0.1);
        assert_eq!(glow.opacity, 0.);
        assert_eq!(ring.opacity, 0.);
        assert_eq!(text.opacity, 0.);
        assert_eq!(ring.top_percent, 51.);
        assert_eq!(text.top_percent, 48.6);
        let [base, glow, ring, text] = art.sample(1.);
        assert!((glow.opacity - 0.7).abs() < 1e-14);
        assert_eq!(glow.rotation_deg, -67.5);
        assert_eq!(glow.scale, 2.5);
        assert_eq!(base.rotation_deg, 0.);
        assert!(ring.scale > glow.scale && text.scale < base.scale);
        assert_eq!(art.sample(3.), art.sample(10.));
    }

    #[test]
    fn admission_rejects_missing_layers_or_non_increasing_keys() {
        let mut broken = source();
        broken["layers"]["text"]["animation"]["curves"][0]["keys"][1]["time"] = 0.into();
        assert!(serde_json::from_value::<StartArtwork>(broken).is_err());
        let mut missing = source();
        missing["layers"].as_object_mut().unwrap().remove("ring");
        assert!(serde_json::from_value::<StartArtwork>(missing).is_err());
    }
}
