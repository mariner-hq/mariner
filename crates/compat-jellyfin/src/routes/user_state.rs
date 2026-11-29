//! Played/favorite state routes.
//!
//! Jellyfin's `UserItemDataDto` is the response for both toggles. Mariner's
//! canonical state is the playback-state row (`completed`) and the favorites
//! table; the adapter only translates.

use crate::auth::AuthenticatedUser;
use crate::dto::UserItemDataDto;
use crate::error::AdapterError;
use crate::mapping::user_item_data;
use crate::state::JellyfinState;
use axum::extract::{Path, State};
use axum::routing::post;
use axum::{Json, Router};
use mariner_core::ItemId;

pub(crate) fn router() -> Router<JellyfinState> {
    Router::new()
        .route(
            "/UserFavoriteItems/:item_id",
            post(mark_favorite).delete(unmark_favorite),
        )
        .route(
            "/UserPlayedItems/:item_id",
            post(mark_played).delete(unmark_played),
        )
}

fn parse_item(id: &str) -> Result<ItemId, AdapterError> {
    ItemId::parse_str(id).map_err(|_| AdapterError::BadRequest("invalid item id".to_owned()))
}

async fn mark_favorite(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<UserItemDataDto>, AdapterError> {
    let item_id = parse_item(&id)?;
    let viewer = auth.viewer(&state).await?;
    state.favorites.add(&viewer, item_id.clone()).await?;

    let playback = state
        .playback
        .get_state(
            auth.id(),
            item_id.clone(),
            auth.is_admin(),
            auth.restriction().as_ref(),
        )
        .await?;
    Ok(Json(user_item_data(&item_id, playback.as_ref(), true)))
}

async fn unmark_favorite(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<UserItemDataDto>, AdapterError> {
    let item_id = parse_item(&id)?;
    state.favorites.remove(auth.id(), item_id.clone()).await?;

    let playback = state
        .playback
        .get_state(
            auth.id(),
            item_id.clone(),
            auth.is_admin(),
            auth.restriction().as_ref(),
        )
        .await?;
    Ok(Json(user_item_data(&item_id, playback.as_ref(), false)))
}

async fn mark_played(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<UserItemDataDto>, AdapterError> {
    set_played(&state, &auth, &id, true).await
}

async fn unmark_played(
    State(state): State<JellyfinState>,
    auth: AuthenticatedUser,
    Path(id): Path<String>,
) -> Result<Json<UserItemDataDto>, AdapterError> {
    set_played(&state, &auth, &id, false).await
}

async fn set_played(
    state: &JellyfinState,
    auth: &AuthenticatedUser,
    id: &str,
    played: bool,
) -> Result<Json<UserItemDataDto>, AdapterError> {
    let item_id = parse_item(id)?;
    let playback = state
        .playback
        .set_played(
            auth.id(),
            item_id.clone(),
            played,
            auth.is_admin(),
            auth.restriction().as_ref(),
        )
        .await?;
    let is_favorite = state
        .favorites
        .is_favorited(auth.id(), item_id.clone())
        .await?;
    Ok(Json(user_item_data(&item_id, Some(&playback), is_favorite)))
}

#[cfg(test)]
mod tests {
    use crate::test_support;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::util::ServiceExt;

    #[tokio::test]
    async fn favorite_and_played_toggles_round_trip() {
        let (state, token, db) = test_support::state_with_admin().await;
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
        let app = crate::router(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/UserFavoriteItems/{}", item.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["IsFavorite"], true);
        assert!(test_support::is_favorited(&db, &item.id).await);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/UserPlayedItems/{}", item.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&res.into_body().collect().await.unwrap().to_bytes()).unwrap();
        assert_eq!(body["Played"], true);
        assert_eq!(body["IsFavorite"], true);
        assert!(
            test_support::progress_for(&db, &item.id)
                .await
                .unwrap()
                .completed
        );

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/UserPlayedItems/{}", item.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(
            !test_support::progress_for(&db, &item.id)
                .await
                .unwrap()
                .completed
        );

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/UserFavoriteItems/{}", item.id))
                    .header("x-emby-token", &token)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert!(!test_support::is_favorited(&db, &item.id).await);
    }
}
