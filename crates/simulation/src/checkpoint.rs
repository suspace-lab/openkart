//! Value snapshots shared by owned simulation and App practice histories.
use crate::{kart, track};
use kart::substep;

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone)]
pub(crate) struct VehicleCheckpoint {
    kart: kart::practice::Checkpoint,
    step: substep::practice::Checkpoint,
}
#[derive(Clone)]
pub(crate) struct DrivingCheckpoint {
    vehicle: VehicleCheckpoint,
    track: track::practice::Checkpoint,
}

impl VehicleCheckpoint {
    #[cfg(feature = "app-world")]
    pub(crate) fn grid(kart: &kart::Kart, step: &substep::Step) -> Result<Self> {
        Ok(Self {
            kart: kart::practice::capture(kart),
            step: substep::practice::capture_owned(step)?,
        })
    }
    #[cfg(feature = "app-world")]
    pub(crate) fn validate_grid(&self, step: &substep::Step) -> Result<()> {
        substep::practice::validate_grid(step, &self.step)
    }
    #[cfg(feature = "app-world")]
    pub(crate) fn capture(kart: &kart::Kart, step: &substep::Step) -> Result<Self> {
        Ok(Self {
            kart: kart::practice::capture(kart),
            step: substep::practice::capture(step)?,
        })
    }
    #[cfg(feature = "app-world")]
    pub(crate) fn validate(&self, step: &substep::Step) -> Result<()> {
        substep::practice::validate(step, &self.step)
    }
    pub(crate) fn restore(&self, kart: &mut kart::Kart, step: &mut substep::Step) {
        kart::practice::restore(kart, &self.kart);
        substep::practice::restore(step, &self.step);
    }
}

impl DrivingCheckpoint {
    #[cfg(feature = "app-world")]
    pub(crate) fn capture(
        kart: &kart::Kart,
        step: &substep::Step,
        track: &track::World,
        actor: u32,
    ) -> Result<Self> {
        Ok(Self {
            vehicle: VehicleCheckpoint::capture(kart, step)?,
            track: track::practice::capture(track, actor)?,
        })
    }

    pub(crate) fn capture_owned(
        kart: &kart::Kart,
        step: &substep::Step,
        track: &track::World,
        actor: u32,
    ) -> Result<Self> {
        Ok(Self {
            vehicle: VehicleCheckpoint {
                kart: kart::practice::capture(kart),
                step: substep::practice::capture_owned(step)?,
            },
            track: track::practice::capture(track, actor)?,
        })
    }

    pub(crate) fn validate_owned(
        &self,
        step: &substep::Step,
        track: &track::World,
        moving_count: usize,
        obstacles: usize,
    ) -> Result<()> {
        substep::practice::validate_owned(step, &self.vehicle.step, moving_count, obstacles)?;
        track::practice::validate(track, &self.track)
    }

    #[cfg(feature = "app-world")]
    pub(crate) fn validate(&self, step: &substep::Step, track: &track::World) -> Result<()> {
        self.vehicle.validate(step)?;
        track::practice::validate(track, &self.track)
    }

    pub(crate) fn restore(
        &self,
        kart: &mut kart::Kart,
        step: &mut substep::Step,
        track: &mut track::World,
    ) {
        self.vehicle.restore(kart, step);
        track::practice::restore(track, &self.track);
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        self.vehicle.kart.retained_bytes()
            + self.vehicle.step.retained_bytes()
            + self.track.retained_bytes()
    }
}
