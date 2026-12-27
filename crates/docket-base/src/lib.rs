//! The parts of docket that do not depend on a tracker.
//!
//! It holds a [`Refusal`] with a fixed list of causes, a [`Plan`] that shows a write before it runs, [`apply`] that runs a plan once
//! and only when its target did not change, a [`Confirmer`] that says yes or no, a [`Secret`] that does not print itself, and a
//! [`Report`] of what an account can do.

mod apply;
mod approval;
mod clean;
mod confirm;
mod ctx;
pub mod describe;
pub mod dialog;
pub mod files;
pub mod hash;
pub mod http;
pub mod json;
mod plan;
mod program;
mod refusal;
mod report;
mod secret;
mod store;
mod tables;
pub mod text;
mod time;
pub mod url;
pub mod yaml;

pub use apply::{apply, Guard, Ledger, MemoryLedger, State, Target};
pub use approval::{Approval, Approvers, ConfirmApproval};
pub use clean::{clean, line};
pub use confirm::{forget_typed, Answer, ConfirmProgram, ConfirmTerminal, Confirmer, Terminal};
pub use ctx::{Ctx, End, Pause};
pub use plan::{short, Change, Clock, Plan, PlanOptions, PLAN_LIFE};
pub use refusal::{refuse, Code, CodeInfo, Error, Refusal, Result, Retry, CODES};
pub use report::{Ability, Account, Can, Report};
pub use secret::{command_token, no_token, static_token, Secret, TokenSource};
pub use store::{Saved, Store};
pub use time::Time;
