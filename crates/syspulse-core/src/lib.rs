#[cfg(not(windows))]
compile_error!("SysPulse solo funciona en Windows");

mod collector;
mod config;
mod control;
mod engine;
mod error;
mod format;
mod model;
mod plan;
mod query;
mod sampler;
mod store;
mod threads;

pub use collector::{Collector, MIN_INTERVAL};
pub use config::{Config, Profile};
pub use control::{Control, DryRun, WindowsControl};
pub use engine::{Engine, Event};
pub use error::{Error, Result};
pub use format::format_bytes;
pub use model::{ProcessId, ProcessInfo, Snapshot};
pub use plan::{Plan, SkipReason, Step, plan};
pub use query::{SortKey, select};
pub use sampler::Sampler;
pub use store::{InstanceLock, SessionSummary, Store};
