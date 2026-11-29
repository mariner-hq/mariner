//! Adapter errors and their Jellyfin-facing HTTP mapping.
//!
//! Jellyfin clients key off status codes. Internal detail (SQL messages, file
//! paths) is logged, never returned: the body carries a short message only.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use mariner_core::services::{ImageServiceError, ServiceError, StreamError};
use mariner_core::ModelError;
use thiserror::Error;

/// An adapter-level failure.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum AdapterError {
    /// No or invalid access token.
    #[error("authentication required")]
    Unauthorized,
    /// The request is malformed (bad id, unsupported image type, ...).
    #[error("{0}")]
    BadRequest(String),
    /// The item/user/artwork does not exist, or is hidden from this viewer.
    #[error("not found")]
    NotFound,
    /// A uniqueness or state conflict.
    #[error("{0}")]
    Conflict(String),
    /// A well-formed request that violates a domain rule.
    #[error("{0}")]
    Unprocessable(String),
    /// The account may not perform the operation.
    #[error("forbidden")]
    Forbidden,
    /// A required capability is not configured.
    #[error("{0}")]
    ServiceUnavailable(String),
    /// An upstream (artwork origin) failure.
    #[error("{0}")]
    BadGateway(String),
    /// An unexpected server failure. Detail is logged, not serialized.
    #[error("{0}")]
    Internal(String),
}

impl AdapterError {
    fn status(&self) -> StatusCode {
        match self {
            AdapterError::Unauthorized => StatusCode::UNAUTHORIZED,
            AdapterError::BadRequest(_) => StatusCode::BAD_REQUEST,
            AdapterError::NotFound => StatusCode::NOT_FOUND,
            AdapterError::Conflict(_) => StatusCode::CONFLICT,
            AdapterError::Unprocessable(_) => StatusCode::UNPROCESSABLE_ENTITY,
            AdapterError::Forbidden => StatusCode::FORBIDDEN,
            AdapterError::ServiceUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            AdapterError::BadGateway(_) => StatusCode::BAD_GATEWAY,
            AdapterError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }

    fn client_message(&self) -> String {
        match self {
            // Never echo the internal detail of a 5xx to a client.
            AdapterError::Internal(_) => "internal server error".to_owned(),
            other => other.to_string(),
        }
    }
}

impl IntoResponse for AdapterError {
    fn into_response(self) -> Response {
        let status = self.status();
        if status.is_server_error() {
            tracing::error!(error = %self, "jellyfin adapter request failed");
        }
        let body = serde_json::json!({ "Message": self.client_message() });
        (status, Json(body)).into_response()
    }
}

impl From<ModelError> for AdapterError {
    fn from(error: ModelError) -> Self {
        match error {
            ModelError::InvalidCredentials | ModelError::InvalidPin => AdapterError::Unauthorized,
            ModelError::InsufficientPermissions => AdapterError::Forbidden,
            ModelError::LibraryNotFound(_)
            | ModelError::MediaItemNotFound(_)
            | ModelError::MediaMetadataNotFound(_)
            | ModelError::MetadataOverrideNotFound(_)
            | ModelError::CollectionNotFound(_)
            | ModelError::TvShowNotFound(_)
            | ModelError::TvSeasonNotFound(_)
            | ModelError::ArtistNotFound(_)
            | ModelError::AlbumNotFound(_)
            | ModelError::GenreNotFound(_)
            | ModelError::CompanyNotFound(_)
            | ModelError::PersonNotFound(_)
            | ModelError::UserNotFound(_)
            | ModelError::ProfileNotFound(_)
            | ModelError::UserFavoriteNotFound(_)
            | ModelError::SmartPlaylistNotFound(_)
            | ModelError::PlaybackStateNotFound(_)
            | ModelError::SubtitleNotFound(_)
            | ModelError::TrickplayNotFound(_)
            | ModelError::DownloadNotFound(_)
            | ModelError::WebhookConfigNotFound(_)
            | ModelError::BackupNotFound(_)
            | ModelError::ScanScheduleNotFound(_)
            | ModelError::SessionNotFound(_)
            | ModelError::DeviceNotFound(_)
            | ModelError::ScheduledTaskNotFound(_)
            | ModelError::JobNotFound(_)
            | ModelError::ShareTokenNotFound(_) => AdapterError::NotFound,
            ModelError::DuplicateLibrary(_)
            | ModelError::DuplicateUser(_)
            | ModelError::DuplicateProfile(_)
            | ModelError::LastAdminLocked(_) => {
                AdapterError::Conflict("resource already exists".into())
            }
            ModelError::RegistrationClosed => AdapterError::Forbidden,
            ModelError::ShareTokenExpired(_)
            | ModelError::ShareTokenRevoked(_)
            | ModelError::ShareTokenScopeMismatch => AdapterError::Forbidden,
            ModelError::PinLocked { .. } => {
                AdapterError::Unprocessable("too many incorrect PIN attempts".into())
            }
            ModelError::InvalidLibraryType(_)
            | ModelError::InvalidSubtitleSource(_)
            | ModelError::InvalidFieldName(_)
            | ModelError::InvalidFieldValue { .. }
            | ModelError::InvalidId(_)
            | ModelError::InvalidModel(_) => AdapterError::Unprocessable("invalid request".into()),
            ModelError::DatabaseError(detail) => AdapterError::Internal(detail),
            // `ModelError` is `#[non_exhaustive]`; an unmapped variant is a
            // server-side condition, so default to 500 (detail logged only).
            other => AdapterError::Internal(other.to_string()),
        }
    }
}

impl From<ServiceError> for AdapterError {
    fn from(error: ServiceError) -> Self {
        match error {
            ServiceError::Repository(model) => model.into(),
            ServiceError::Profile(profile) => AdapterError::Unprocessable(profile.to_string()),
            ServiceError::Preference(preference) => {
                AdapterError::Unprocessable(preference.to_string())
            }
            ServiceError::Unavailable(detail) => AdapterError::ServiceUnavailable(detail),
            ServiceError::Provider(provider) => AdapterError::BadGateway(provider.to_string()),
            ServiceError::Enrichment(enrichment) => AdapterError::Internal(enrichment.to_string()),
            ServiceError::OidcDiscovery(detail) => AdapterError::Internal(detail),
            ServiceError::LibraryPathInvalid { .. }
            | ServiceError::LibraryPathLocked { .. }
            | ServiceError::InvalidInput(_) => AdapterError::Unprocessable(error.to_string()),
            ServiceError::WriteActorNotConfigured
            | ServiceError::ItemServiceNotConfigured
            | ServiceError::TrickplayPoolNotConfigured => AdapterError::Internal(error.to_string()),
            other => AdapterError::Internal(other.to_string()),
        }
    }
}

impl From<ImageServiceError> for AdapterError {
    fn from(error: ImageServiceError) -> Self {
        match error {
            ImageServiceError::NotFound { .. } => AdapterError::NotFound,
            ImageServiceError::FetchFailed { .. } | ImageServiceError::NotAnImage { .. } => {
                AdapterError::BadGateway("artwork origin unavailable".into())
            }
            ImageServiceError::Repository(model) => model.into(),
            ImageServiceError::Client(detail) | ImageServiceError::Write(detail) => {
                AdapterError::Internal(detail)
            }
            other => AdapterError::Internal(other.to_string()),
        }
    }
}

impl From<StreamError> for AdapterError {
    fn from(error: StreamError) -> Self {
        match error {
            StreamError::ItemNotFound(_) | StreamError::FileMissing(_) => AdapterError::NotFound,
            StreamError::DatabaseError(detail) => AdapterError::Internal(detail),
            other => AdapterError::Internal(other.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_error_display_is_stable() {
        assert_eq!(
            AdapterError::Unauthorized.to_string(),
            "authentication required"
        );
        assert_eq!(AdapterError::BadRequest("bad".into()).to_string(), "bad");
        assert_eq!(AdapterError::NotFound.to_string(), "not found");
        // `Display` carries the raw detail; `client_message` is what redacts it.
        assert_eq!(
            AdapterError::Internal("secret".into()).to_string(),
            "secret"
        );
    }
}
