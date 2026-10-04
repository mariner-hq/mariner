use thiserror::Error;

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors that can occur while loading or resolving [`Config`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ConfigError {
    /// An explicitly-provided config file path does not exist on disk.
    #[error("config file not found: {0}")]
    FileNotFound(String),

    /// The config file exists but could not be parsed as valid TOML.
    #[error("failed to parse config file: {0}")]
    ParseError(String),

    /// An environment variable has a value that cannot be converted to the
    /// expected type.
    #[error("invalid environment variable {key}={value}: {detail}")]
    InvalidEnvVar {
        /// The variable name (e.g. `MARINER_SERVER__PORT`).
        key: String,
        /// The raw value found in the environment.
        value: String,
        /// A human-readable explanation of why it is invalid.
        detail: String,
    },

    /// The configuration is internally inconsistent (e.g. TLS cert path
    /// is set but key path is not).
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
}
