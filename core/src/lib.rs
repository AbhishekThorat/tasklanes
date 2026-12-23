//! Tasklanes core: tasks as folders (scratch or your own), optional git worktrees per repo,
//! real terminals per task for any harness, and a `done` that never loses work.
pub mod agents;
pub mod deps;
pub mod engine;
pub mod error;
pub mod git;
pub mod service;
pub mod skills;
pub mod term;

pub use engine::{
    DoneCheck, DoneOpts, DoneResult, Engine, InitOpts, Leftovers, NewTask, PatchMode, Task,
};
pub use error::{Result, TsError};
