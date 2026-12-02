use thiserror::Error;

// ---------------------------------------------------------------------------
// Error type
// ---------------------------------------------------------------------------

/// Errors that can occur while loading or resolving [`Config`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[non_exhaustive]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_error_display_is_stable() {
        assert_eq!(
            ConfigError::FileNotFound("/etc/mariner.toml".into()).to_string(),
            "config file not found: /etc/mariner.toml"
        );
        assert_eq!(
            ConfigError::ParseError("unexpected token".into()).to_string(),
            "failed to parse config file: unexpected token"
        );
        assert_eq!(
            ConfigError::InvalidEnvVar {
                key: "MARINER_SERVER__PORT".into(),
                value: "abc".into(),
                detail: "expected a u16".into(),
            }
            .to_string(),
            "invalid environment variable MARINER_SERVER__PORT=abc: expected a u16"
        );
        assert_eq!(
            ConfigError::InvalidConfig("tls cert without key".into()).to_string(),
            "invalid configuration: tls cert without key"
        );
    }
}
