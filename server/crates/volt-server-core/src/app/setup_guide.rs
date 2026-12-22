//! How far the guided setup got, so an owner can leave it and carry on later from
//! any browser. What each step sets up lives with the feature it belongs to.

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

use super::App;
use crate::authz::model::ActorContext;

pub(super) const SETUP_GUIDE_SECTION: &str = "volt-setup-guide";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupStep {
    Name,
    Libraries,
    Artwork,
    RemoteAccess,
    People,
    Devices,
}

/// The guide's progress. A step counts as visited once the owner moved past it,
/// whether they did what it asks or skipped it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupGuide {
    pub visited: Vec<SetupStep>,
    pub finished: bool,
}

impl App {
    /// `None` until someone opens the guide.
    pub fn setup_guide(&self, actor: &ActorContext) -> Result<Option<SetupGuide>> {
        self.authz
            .can_manage_configuration(actor)
            .map_err(|error| anyhow!(error.to_string()))?;
        Ok(self
            .configuration
            .override_value(SETUP_GUIDE_SECTION)?
            .map(serde_json::from_value)
            .transpose()?)
    }

    /// Records that the guide was opened, and optionally that a step was passed or
    /// that the guide is finished. Leaves out whatever isn't given.
    pub fn update_setup_guide(
        &self,
        actor: &ActorContext,
        visited: Option<SetupStep>,
        finished: Option<bool>,
    ) -> Result<SetupGuide> {
        let saved = self.setup_guide(actor)?;
        let mut guide = saved.clone().unwrap_or_default();
        if let Some(step) = visited
            && !guide.visited.contains(&step)
        {
            guide.visited.push(step);
            guide.visited.sort();
        }
        if let Some(finished) = finished {
            guide.finished = finished;
        }
        if saved.as_ref() != Some(&guide) {
            self.save_configuration_override(
                actor,
                SETUP_GUIDE_SECTION,
                serde_json::to_value(&guide)?,
            )?;
        }
        Ok(guide)
    }
}
