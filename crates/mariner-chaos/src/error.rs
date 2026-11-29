use thiserror::Error;

/// What a chaos scenario reports when its contract is violated.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ChaosError {
    /// An observed lifecycle property did not hold (the harness's assertion).
    #[error("{0}")]
    Contract(String),

    /// Filesystem or process-spawn failure while setting up the scenario.
    #[error(transparent)]
    Io(#[from] std::io::Error),

    /// Database setup or query failure.
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),

    /// Applying the schema migrations failed.
    #[error(transparent)]
    Migrate(#[from] sqlx::migrate::MigrateError),

    /// The write actor rejected a command.
    #[error(transparent)]
    Write(#[from] mariner_db::write_actor::WriteError),

    /// A background task panicked or was cancelled.
    #[error("background task failed: {0}")]
    Join(#[from] tokio::task::JoinError),
}

/// Result type used by every scenario.
pub type ChaosResult<T> = Result<T, ChaosError>;
