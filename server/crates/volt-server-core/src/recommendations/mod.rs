//! Local recommendation domain: raw evidence -> preferences -> indexed candidates -> ranking.
pub mod categories;
pub mod features;
pub mod jobs;
pub mod learning;
pub mod model;
pub mod home;
pub mod ranking;
pub mod service;
pub mod store;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod simulation_tests;
