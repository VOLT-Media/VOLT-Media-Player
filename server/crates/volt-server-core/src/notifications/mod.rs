//! Tells people about new episodes and movies, their recordings and server problems.
//!
//! [`crate::server_events`] records what happened. The dispatcher turns each event into
//! one notification per person it concerns, in the same transaction as its place in the
//! event log. The delivery loop then sends them to browsers; phone apps collect theirs.

pub mod model;
pub mod service;

mod delivery;
mod dispatch;
mod store;
#[cfg(test)]
mod tests;
mod web_push;
mod wording;
