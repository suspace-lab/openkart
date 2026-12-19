use super::{err, finite3};
use crate::ai::V;
use crate::scenario_ai::{overlap, PairBody};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

const MISSING_POSITION: &str = "Native siren collision body missing";
const MISSING_HALF_EXTENTS: &str = "Native siren collision shape missing";

#[derive(Clone)]
pub(super) struct CollisionBody(Result<Shape, String>);

#[derive(Clone, Copy)]
struct Shape {
    position: [f64; 3],
    matrix: [f64; 9],
    half_extents: [f64; 3],
}

impl Default for CollisionBody {
    fn default() -> Self {
        Self(Err(MISSING_POSITION.into()))
    }
}

impl<'de> Deserialize<'de> for CollisionBody {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::read(&Value::deserialize(deserializer)?))
    }
}

impl CollisionBody {
    pub(super) fn read(wire: &Value) -> Self {
        Self((|| {
            let position = finite3(&wire["position"]).ok_or(MISSING_POSITION)?;
            let matrix =
                serde::Deserialize::deserialize(&wire["matrix"]).map_err(|e| e.to_string())?;
            let half_extents = finite3(&wire["half"]).ok_or(MISSING_HALF_EXTENTS)?;
            Ok(Shape {
                position,
                matrix,
                half_extents,
            })
        })())
    }

    pub(super) fn from_native(
        position: [f64; 3],
        matrix: [f64; 9],
        half_extents: [f64; 3],
    ) -> Self {
        Self((|| {
            if !position.iter().all(|word| word.is_finite()) {
                return Err(MISSING_POSITION.into());
            }
            if !matrix.iter().all(|word| word.is_finite()) {
                return Err("invalid type: null, expected f64".into());
            }
            if !half_extents.iter().all(|word| word.is_finite()) {
                return Err(MISSING_HALF_EXTENTS.into());
            }
            Ok(Shape {
                position,
                matrix,
                half_extents,
            })
        })())
    }

    fn read_pair(&self) -> Result<PairBody, String> {
        let shape = self.0.as_ref().map_err(err)?;
        Ok(PairBody {
            position: V::read(&shape.position),
            matrix: shape.matrix,
            half: shape.half_extents.map(|value| value as f32 as f64),
            velocity: V::default(),
            angular: V::default(),
            mass: 1.,
        })
    }

    pub(super) fn overlaps(&self, other: &Self) -> Result<bool, String> {
        Ok(overlap(&self.read_pair()?, &other.read_pair()?))
    }
}
