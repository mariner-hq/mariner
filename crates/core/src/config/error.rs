use thiserror::Error;

/// Errors that can occur while loading or resolving [`Config`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConfigError {
    #[error("config file not found: {0}")]
    FileNotFound(String),

    #[error("failed to parse config file: {0}")]
    ParseError(String),

    #[error("invalid environment variable {key}={value}: {detail}")]
    InvalidEnvVar {
        /// The variable name (e.g. `MARINER_SERVER__PORT`).
        key: String,
        value: String,
        detail: String,
    },

    /// The configuration is internally inconsistent (e.g. a TLS cert path without a key path).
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
