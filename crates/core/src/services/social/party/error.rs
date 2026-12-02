//! Party error.

use super::*;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum PartyError {
    #[error("party not found: {0}")]
    PartyNotFound(String),
    /// Item missing, restricted, or ungranted — same no-existence-leak stance
    /// as the stream routes (404, generic message).
    #[error("item not available")]
    ItemUnavailable(String),
    #[error("you are not a participant in this party")]
    NotAParticipant,
    #[error("you are already in this party on another device")]
    SeatTaken,
    #[error("this party is full")]
    PartyFull,
    #[error("this party is not playing")]
    PartyEnded,
    #[error("this party has already started")]
    AlreadyStarted,
    #[error("a participant no longer has access to this item: {0}")]
    ParticipantLostAccess(String),
    #[error("this item cannot be watched together")]
    InvalidItemKind,
    #[error("chat message is empty")]
    ChatEmpty,
    #[error("chat message is too long")]
    ChatTooLong,
    #[error("that reaction is not supported")]
    InvalidReaction,
    #[error("you are sending messages too quickly")]
    ChatThrottled,
    #[error("too many active parties — try again shortly")]
    RegistryFull,
    /// The caller already holds the per-user seat bound
    /// ([`PARTY_MAX_ACTIVE_ROOMS_PER_USER`]) — one user cannot squat the
    /// registry alone (gauntlet M3).
    #[error("you already have too many active parties — finish or leave one first")]
    TooManyActiveParties,
    /// The shared-HLS transcode slot is held (solo or another party) — the
    /// API surfaces this as the same 503-with-retry solo players get.
    #[error("another stream is currently being transcoded")]
    Busy,
    #[error(transparent)]
    Hls(#[from] HlsServiceError),
    #[error("database error: {0}")]
    Database(String),
    #[error("party error: {0}")]
    Internal(String),
}

impl From<ModelError> for PartyError {
    fn from(e: ModelError) -> Self {
        match e {
            ModelError::MediaItemNotFound(id) => PartyError::ItemUnavailable(id),
            ModelError::DatabaseError(msg) => PartyError::Database(msg),
            other => PartyError::Internal(other.to_string()),
        }
    }
}

impl From<ServiceError> for PartyError {
    fn from(e: ServiceError) -> Self {
        match e {
            ServiceError::Repository(repo) => PartyError::from(repo),
            other => PartyError::Internal(other.to_string()),
        }
    }
}
