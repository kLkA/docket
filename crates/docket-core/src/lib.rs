//! Reads and changes the issues of a tracker for a person or an AI agent.
//!
//! Reads are direct. A write has two steps: a function `plan_...` shows the change, and [`Client::apply`] makes it once, after a
//! confirmation, when the values that it depends on did not change. Rules of a team, such as allowed moves, come from a file or from the
//! program; see [`Rules`]. Every error that a caller can act on is a refusal.
//!
//! The crate knows no service. A module gives it a [`Service`].

mod client;
mod issue;
mod manage;
mod project;
mod rules;
mod service;
#[cfg(feature = "fake")]
pub mod testing;
mod write;

pub use client::*;
pub use issue::*;
pub use manage::*;
pub use project::*;
pub use rules::*;
pub use service::*;
pub use write::*;

/// The version of docket, without the v of the tag.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
