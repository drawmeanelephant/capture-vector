//! Crate-wide error type. Lane crates wrap this or their own typed errors;
//! Boris stderr/exit codes always travel as data, never stringified away.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    /// Cancellation is causal terminal evidence, not an engine failure.
    /// Keep it typed across the engine port so product surfaces cannot
    /// confuse a user cancellation with a refusal after stringification.
    #[error("engine: cancelled; child process group killed")]
    EngineCancelled,
    /// The engine refused or failed before a child process existed, so no
    /// external transport could have been contacted.
    #[error("engine did not start: {0}")]
    EngineNotStarted(String),
    #[error("engine: {0}")]
    Engine(String),
    #[error("store: {0}")]
    Store(String),
    #[error("contract drift: {0}")]
    ContractDrift(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;
