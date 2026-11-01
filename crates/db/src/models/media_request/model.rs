//! Media-request data model.

use crate::models::error::ModelError;
use crate::{MediaRequestId, UserId};
use std::str::FromStr;

/// Where a request came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestSource {
    /// A snapshot of a configured metadata-provider result.
    Provider,
    /// The provider-unavailable fallback: title + optional description.
    Manual,
}

impl RequestSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            RequestSource::Provider => "provider",
            RequestSource::Manual => "manual",
        }
    }
}

impl FromStr for RequestSource {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "provider" => Ok(RequestSource::Provider),
            "manual" => Ok(RequestSource::Manual),
            other => Err(ModelError::InvalidFieldValue {
                field_name: "source".into(),
                message: format!("unknown request source: {other}"),
            }),
        }
    }
}

/// The terminal states an admin can move a pending request into, plus the
/// waiting state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestStatus {
    Pending,
    Added,
    Declined,
    Exists,
}

impl RequestStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            RequestStatus::Pending => "pending",
            RequestStatus::Added => "added",
            RequestStatus::Declined => "declined",
            RequestStatus::Exists => "exists",
        }
    }

    /// True when the request can still be resolved or withdrawn.
    pub fn is_pending(&self) -> bool {
        matches!(self, RequestStatus::Pending)
    }
}

impl FromStr for RequestStatus {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pending" => Ok(RequestStatus::Pending),
            "added" => Ok(RequestStatus::Added),
            "declined" => Ok(RequestStatus::Declined),
            "exists" => Ok(RequestStatus::Exists),
            other => Err(ModelError::InvalidFieldValue {
                field_name: "status".into(),
                message: format!("unknown request status: {other}"),
            }),
        }
    }
}

/// The media type of a provider request. Manual requests have no type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestMediaType {
    Movie,
    Tv,
}

impl RequestMediaType {
    pub fn as_str(&self) -> &'static str {
        match self {
            RequestMediaType::Movie => "movie",
            RequestMediaType::Tv => "tv",
        }
    }
}

impl FromStr for RequestMediaType {
    type Err = ModelError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "movie" => Ok(RequestMediaType::Movie),
            "tv" => Ok(RequestMediaType::Tv),
            other => Err(ModelError::InvalidFieldValue {
                field_name: "media_type".into(),
                message: format!("unknown request media type: {other} (expected 'movie' or 'tv')"),
            }),
        }
    }
}

// Bridge all three enums to/from SQLite TEXT, matching `ShareScope`.
macro_rules! sql_text_enum {
    ($ty:ty) => {
        impl sqlx::Type<sqlx::Sqlite> for $ty {
            fn type_info() -> <sqlx::Sqlite as sqlx::Database>::TypeInfo {
                <String as sqlx::Type<sqlx::Sqlite>>::type_info()
            }
        }

        impl<'r> sqlx::Decode<'r, sqlx::Sqlite> for $ty {
            fn decode(
                value: <sqlx::Sqlite as sqlx::Database>::ValueRef<'r>,
            ) -> Result<Self, Box<dyn std::error::Error + 'static + Send + Sync>> {
                let s = <String as sqlx::Decode<'r, sqlx::Sqlite>>::decode(value)?;
                <$ty>::from_str(&s).map_err(|e| e.to_string().into())
            }
        }
    };
}

sql_text_enum!(RequestSource);
sql_text_enum!(RequestStatus);
sql_text_enum!(RequestMediaType);

/// A media-request row.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaRequest {
    pub id: MediaRequestId,
    pub requested_by: UserId,
    pub source: RequestSource,
    pub provider: Option<String>,
    pub provider_id: Option<String>,
    pub media_type: Option<RequestMediaType>,
    pub title: String,
    pub description: Option<String>,
    pub overview: Option<String>,
    pub year: Option<i64>,
    pub poster_url: Option<String>,
    pub runtime_minutes: Option<i64>,
    pub release_date: Option<String>,
    pub content_rating: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
    pub note: Option<String>,
    pub status: RequestStatus,
    pub resolved_by: Option<UserId>,
    pub resolved_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// The provider-sourced part of a new request. Every field here is a
/// snapshot fetched server-side; the client never supplies any of it.
#[derive(Debug, Clone)]
pub struct ProviderRequestSnapshot {
    pub provider: String,
    pub provider_id: String,
    pub media_type: RequestMediaType,
    pub title: String,
    pub overview: Option<String>,
    pub year: Option<i64>,
    pub poster_url: Option<String>,
    pub runtime_minutes: Option<i64>,
    pub release_date: Option<String>,
    pub content_rating: Option<String>,
    pub vote_average: Option<f64>,
    pub vote_count: Option<i64>,
}

/// Fields needed to insert a new (always `pending`) request.
///
/// A discriminated shape on purpose: a provider request cannot be built
/// without its provider identity and media type, and a manual request cannot
/// carry provider fields. The database CHECK is the backstop, not the only
/// enforcement.
#[derive(Debug, Clone)]
pub enum NewMediaRequest {
    Provider {
        requested_by: UserId,
        snapshot: Box<ProviderRequestSnapshot>,
        note: Option<String>,
        created_at: i64,
        updated_at: i64,
    },
    Manual {
        requested_by: UserId,
        title: String,
        description: Option<String>,
        created_at: i64,
        updated_at: i64,
    },
}

/// A request row joined with its requester and, for provider rows, any
/// existing library entity the provider key resolves to.
#[derive(Debug, Clone, PartialEq)]
pub struct AdminMediaRequest {
    pub request: MediaRequest,
    pub requester_username: String,
    pub requester_display_name: Option<String>,
    /// `provider_ids.entity_id` when the requested provider title is already
    /// in the library. Informational only; always `None` for manual requests.
    pub existing_entity_id: Option<String>,
}
