use thiserror::Error;

/// What a chaos scenario reports when its lifecycle contract is violated.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ChaosError {
    /// An observed lifecycle property did not hold (the harness's assertion).
    #[error("{0}")]
    Contract(String),

    /// Filesystem or process-spawn failure while setting up the scenario.
    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),

    #[error(transparent)]
    Migrate(#[from] sqlx::migrate::MigrateError),

    #[error(transparent)]
    Write(#[from] mariner_db::write_actor::WriteError),

    #[error("background task failed: {0}")]
    Join(#[from] tokio::task::JoinError),
}

pub type ChaosResult<T> = Result<T, ChaosError>;
