//! Item artwork routes.
//!
//! Jellyfin clients derive image URLs from `BaseItemDto.ImageTags` and request
//! `GET /Items/{itemId}/Images/{imageType}`. The adapter maps the Jellyfin image
//! type onto Mariner's artwork kinds and serves through `ImageService` (the
//! same fetch-through local cache as the native routes).
//!
//! Supported types: `Primary` → `poster`, `Backdrop`/`Art` → `backdrop`,
//! `Thumb`/`Screenshot` → `still`. Every other Jellyfin image type (`Logo`,
//! `Banner`, `Disc`, ...) is not modelled by Mariner's artwork cache and
//! returns 404.

use crate::auth::AuthenticatedUser;
use crate::error::AdapterError;
use crate::state::JellyfinState;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use mariner_core::services::{CachedImage, ImageResolution, ServiceError};
use mariner_core::{ItemId, ModelError, ShowId};

const IMMUTABLE_CACHE_CONTROL: &str = "public, max-age=31536000, immutable";

pub(crate) fn router() -> Router<JellyfinState> {
    Router::new().route("/Items/:item_id/Images/:image_type", get(get_item_image))
}

fn artwork_kind(image_type: &str) -> Option<&'static str> {
    match image_type.to_ascii_lowercase().as_str() {
        "primary" => Some("poster"),
        "backdrop" | "art" => Some("backdrop"),
        "thumb" | "screenshot" => Some("still"),
        _ => None,
    }
}

async fn get_item_image(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
    Path((id, image_type)): Path<(String, String)>,
) -> Result<Response, AdapterError> {
    let images = state
        .images
        .as_ref()
        .ok_or_else(|| AdapterError::ServiceUnavailable("image cache not configured".to_owned()))?;
    let kind = artwork_kind(&image_type).ok_or(AdapterError::NotFound)?;
    let item_id = ItemId::parse_str(&id)
        .map_err(|_| AdapterError::BadRequest("invalid item id".to_owned()))?;

    // A Jellyfin item id is either a media file or a TV show (library
    // listings emit `Series`). Resolve the media-item path through the same
    // grant + parental gate as every native content read; when that reports
    // not-found, fall back to the show surface.
    let restriction = auth.restriction();
    let resolved = match state
        .browse
        .get_item(
            item_id.clone(),
            restriction.as_ref(),
            Some(auth.id()),
            auth.is_admin(),
        )
        .await
    {
        Ok(_) => images.resolve_item(&item_id, kind).await?,
        Err(ServiceError::Repository(ModelError::MediaItemNotFound(_))) => {
            let show_id = ShowId::parse_str(&id)
                .map_err(|_| AdapterError::BadRequest("invalid item id".to_owned()))?;
            state
                .shows
                .get_show(show_id.clone(), Some((&auth.id(), auth.is_admin())))
                .await?;
            mariner_core::services::parental::assert_show_viewable(
                images.pool(),
                restriction.as_ref(),
                show_id.clone(),
            )
            .await?;
            images.resolve_show(&show_id, kind).await?
        }
        Err(error) => return Err(error.into()),
    };

    match resolved {
        ImageResolution::Cached(CachedImage { path, content_type }) => {
            let bytes = tokio::fs::read(&path).await.map_err(|error| {
                AdapterError::Internal(format!("cached image {path:?} unreadable: {error}"))
            })?;
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, content_type)
                .header(header::CACHE_CONTROL, IMMUTABLE_CACHE_CONTROL)
                .body(Body::from(bytes))
                .map_err(|error| {
                    AdapterError::Internal(format!("failed to build image response: {error}"))
                })
        }
        ImageResolution::Redirect(url) => Response::builder()
            .status(StatusCode::FOUND)
            .header(header::LOCATION, url)
            .body(Body::empty())
            .map_err(|error| {
                AdapterError::Internal(format!("failed to build image redirect: {error}"))
            }),
        ImageResolution::NotFound => Err(AdapterError::NotFound),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn primary_image_redirects_when_cache_disabled() {
        let (mut state, token, db) = test_support::state_with_admin().await;
        let library = test_support::seed_movie_library(&db, "Movies", "movies").await;
        let item = test_support::seed_item(
            &db,
            &library,
            "movies/Heat.1995.mkv",
            "Heat",
            Some("R"),
            170,
        )
        .await;
        test_support::seed_item_image(&db, &item.id, "poster", "https://art.example/poster.jpg")
            .await;
        state = test_support::with_images(state, &db, false);
        let app = crate::router(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/Items/{}/Images/Primary", item.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FOUND);
        assert_eq!(
            res.headers().get(header::LOCATION).unwrap(),
            "https://art.example/poster.jpg"
        );

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/Items/{}/Images/Logo", item.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let _ = res.into_body().collect().await;
    }
}
