//! Typed errors of the ingest port. No adapter may panic across the port boundary, and
//! no message carries an address, a port, a stream id or a passphrase.

use std::fmt;

use crate::config::ConfigError;

/// Why a session could not be created.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateError {
    /// The configuration breaks a rule of the port ([`ConfigError`]).
    InvalidConfig(ConfigError),
    /// This adapter does not support an option of the configuration (for example a
    /// key length it cannot do). `what` names the option, never its value.
    Unsupported {
        /// The option, for diagnostics.
        what: &'static str,
    },
}

impl From<ConfigError> for CreateError {
    fn from(error: ConfigError) -> Self {
        CreateError::InvalidConfig(error)
    }
}

impl fmt::Display for CreateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CreateError::InvalidConfig(e) => write!(f, "invalid configuration: {e}"),
            CreateError::Unsupported { what } => write!(f, "unsupported: {what}"),
        }
    }
}

impl std::error::Error for CreateError {}

/// Why [`IngestSession::start`](crate::IngestSession::start) failed. Network failures
/// are never start errors: they arrive later as [`IngestState`](crate::IngestState)
/// changes, because `start` does no network work.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// `start` was called twice, or after `stop`.
    AlreadyStarted,
    /// The I/O thread could not be spawned.
    Spawn,
}

impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StartError::AlreadyStarted => f.write_str("already started"),
            StartError::Spawn => f.write_str("could not start the receive thread"),
        }
    }
}

impl std::error::Error for StartError {}
