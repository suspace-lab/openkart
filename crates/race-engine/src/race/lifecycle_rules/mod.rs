//! Shared story/license/challenger lifecycle rules; host/app callbacks execute
//! returned effects, and return observations at the original synchronous seams.
mod story;
use crate::license_targets::TargetFlags;
use crate::race_modes::{Lesson, LessonAction, LessonObservation};
use crate::{RuntimeError, RuntimeErrorExt};
use bevy::prelude::*;
pub(crate) use openkart_rules::lifecycle_rules::challenger::{
    Challenger, ChallengerSample, ChallengerSnapshot, PursuitFrame,
};
pub(crate) use openkart_rules::lifecycle_rules::checkpoint::{
    Checkpoint, CheckpointSnapshot, CheckpointSurface,
};
pub(crate) use openkart_rules::lifecycle_rules::knockout::{
    Knockout, KnockoutRow, KnockoutSnapshot, KnockoutUpdate,
};
use openkart_rules::lifecycle_rules::{
    challenger::{ChallengerConfig, ChallengerRequest},
    checkpoint::{CheckpointConfig, CheckpointRequest},
    knockout::{KnockoutConfig, KnockoutRequest},
};
use serde_json::{json, Value};
pub(crate) use story::*;
mod story_commands;
mod story_types;
use openkart_rules::wire::{boolean_or_false, number_or_zero, text_or_empty};
use openkart_simulation::app_runtime::number_word as tick;
use story_commands::{
    CountdownStep, StoryCommand, StoryInfo, StoryPlan, StoryReply, StoryRequest, StoryStatePatch,
};
use story_types::{ActionTime, RouteHint, StoryConfig, StoryConfigPatch, StoryKind};
pub(crate) use story_types::{DriverRuleBindings, LessonDisplay, StoryAction, StoryFrame};
fn err(value: impl ToString) -> RuntimeError {
    RuntimeError::message(&value.to_string())
}
pub(crate) enum Owner {
    Challenger(Challenger),
    Story(Story),
    Checkpoint(Checkpoint),
    Knockout(Knockout),
}
impl Owner {
    pub fn new(kind: &str, v: &Value) -> Result<Self, RuntimeError> {
        match kind {
            "story-checkpoint" => CheckpointConfig::from_wire(v)
                .map(Checkpoint::new)
                .map(Self::Checkpoint)
                .map_err(err),
            "story-knockout" => KnockoutConfig::from_wire(v)
                .map(Knockout::new)
                .map(Self::Knockout)
                .map_err(err),
            "challenger-lifecycle" => ChallengerConfig::from_wire(v)
                .map(Challenger::new)
                .map(Self::Challenger)
                .map_err(err),
            "story-lifecycle" | "license-lifecycle" | "time-attack-lifecycle" => {
                Ok(Self::Story(Story::new(StoryInit::read(kind, v)?)))
            }
            _ => Err(err("Unknown lifecycle rule kind")),
        }
    }
    pub(crate) fn rule_phase(&self) -> u32 {
        match self {
            Self::Story(story) => story.rule_phase(),
            _ => 0,
        }
    }
    pub(crate) fn story_snapshot(&self) -> Result<StorySnapshot, RuntimeError> {
        match self {
            Self::Story(story) => Ok(story.diagnostics()),
            _ => Err(err("Foreign native story rule")),
        }
    }
    pub fn snapshot(&self) -> Value {
        match self {
            Self::Challenger(c) => json!(c.diagnostics()),
            Self::Story(s) => s.snapshot(),
            Self::Checkpoint(c) => json!(c.diagnostics()),
            Self::Knockout(k) => json!(k.diagnostics()),
        }
    }
    pub fn command(&mut self, world: &mut World, cmd: &Value) -> Result<Value, RuntimeError> {
        self.command_with(&mut crate::race_modes::LegacyModeContext(world), cmd)
    }
    pub(crate) fn command_with<C: crate::race_modes::ModeContext>(
        &mut self,
        world: &mut C,
        cmd: &Value,
    ) -> Result<Value, RuntimeError> {
        if text_or_empty(&cmd["op"]) == "snapshot" {
            return Ok(self.snapshot());
        }
        match self {
            Self::Challenger(c) => c
                .apply(ChallengerRequest::from_wire(cmd))
                .map(|reply| json!(reply))
                .map_err(err),
            Self::Story(s) => s.command(world, cmd),
            Self::Checkpoint(c) => c
                .apply(CheckpointRequest::from_wire(cmd))
                .map(|reply| json!(reply))
                .map_err(err),
            Self::Knockout(k) => k
                .apply(KnockoutRequest::from_wire(cmd))
                .map(|reply| json!(reply))
                .map_err(err),
        }
    }
}
