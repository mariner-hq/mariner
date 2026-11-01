//! JSON/query extractors that keep the project's error envelope.
//!
//! Axum's default `Json`/`Query` rejections are plain text with their own
//! status codes. Every public endpoint documents `{code, message}` bodies, so
//! typed bodies and enums use these wrappers instead.

use async_trait::async_trait;
use axum::extract::{FromRequest, FromRequestParts, Query};
use axum::http::request::Parts;
use axum::Json;
use serde::de::DeserializeOwned;

use crate::error::ApiError;

/// `Json<T>` whose rejection is a normal `ApiError` (422 with an `ErrorBody`).
pub struct ApiJson<T>(pub T);

#[async_trait]
impl<T> FromRequest<crate::AppState> for ApiJson<T>
where
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(
        request: axum::extract::Request,
        state: &crate::AppState,
    ) -> Result<Self, Self::Rejection> {
        Json::<T>::from_request(request, state)
            .await
            .map(|Json(value)| Self(value))
            .map_err(|rejection| ApiError::UnprocessableEntity(rejection.body_text()))
    }
}

/// `Query<T>` whose rejection is a normal `ApiError` (422 with an `ErrorBody`).
pub struct ApiQuery<T>(pub T);

#[async_trait]
impl<T> FromRequestParts<crate::AppState> for ApiQuery<T>
where
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &crate::AppState,
    ) -> Result<Self, Self::Rejection> {
        Query::<T>::from_request_parts(parts, state)
            .await
            .map(|Query(value)| Self(value))
            .map_err(|rejection| ApiError::UnprocessableEntity(rejection.body_text()))
    }
}
