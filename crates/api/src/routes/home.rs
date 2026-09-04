//! Home feed route — ONE request that carries everything the home page
//! renders.
//!
//! The SPA used to assemble home from several parallel calls (libraries,
//! per-library recent items, continue-watching, favorites). This endpoint
//! replaces those content calls with a single round trip. The composition and
//! the "only presentable content" curation rules live in the core
//! [`HomeService`](mariner_core::services::HomeService) (ADR-022/027); this
//! handler maps the composed domain feed onto DTOs and resolves the
//! episode → season → show poster fallback for the two flat item lists
//! (`art_chain_resolved`), so the client renders them without a single
//! follow-up season/show request.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::parental::ContentRestriction;

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::{
    HomeLibraryRowResponse, HomeResponse, ItemResponse, LibraryItemResponse, LibraryResponse,
};

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody;

/// The home feed route.
pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/home", get(get_home))
}

/// Serve the whole home feed in one request.
#[utoipa::path(
    get,
    path = "/api/v1/home",
    responses(
        (status = 200, description = "The home feed: featured, continue-watching, favorites, and per-library recent additions", body = HomeResponse),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "home"
)]
pub async fn get_home(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<HomeResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.user.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let user_id = auth.id();
    let is_admin = auth.is_admin();

    // Compose the whole feed domain-side (one scan per library serves both the
    // rows and the featured union; continue-watching and favorites are the
    // user-action lists and are never filtered).
    let feed = state
        .home_service
        .compose(&user_id, is_admin, restriction.as_ref())
        .await?;

    // Resolve the episode → season → show poster fallback in two batched
    // queries per list, so the item DTOs below are fully self-contained (the
    // client renders them without follow-up season/show requests).
    let continue_art = state
        .browse_service
        .resolve_episode_poster_fallback(&feed.continue_watching)
        .await?;
    let continue_watching: Vec<ItemResponse> = feed
        .continue_watching
        .iter()
        .filter_map(|item| {
            let s = feed.continue_states.get(&item.item.id)?;
            Some(
                ItemResponse::from_enriched(item)
                    .with_playback_position(s.position_seconds, s.duration_seconds)
                    .with_resolved_episode_art(continue_art.get(&item.item.id)),
            )
        })
        .collect();

    let favorites_art = state
        .browse_service
        .resolve_episode_poster_fallback(&feed.favorites)
        .await?;
    let favorites: Vec<ItemResponse> = feed
        .favorites
        .iter()
        .map(|item| {
            ItemResponse::from_enriched(item)
                .with_resolved_episode_art(favorites_art.get(&item.item.id))
        })
        .collect();

    let libraries: Vec<LibraryResponse> = feed
        .libraries
        .iter()
        .map(|wc| LibraryResponse::from_library(&wc.library, wc.item_count))
        .collect();
    let featured: Vec<LibraryItemResponse> = feed
        .featured
        .iter()
        .map(LibraryItemResponse::from_entry)
        .collect();
    let rows: Vec<HomeLibraryRowResponse> = feed
        .rows
        .into_iter()
        .map(|row| {
            HomeLibraryRowResponse::from_parts(
                LibraryResponse::from_library(&row.library.library, row.library.item_count),
                row.recently_added
                    .iter()
                    .map(LibraryItemResponse::from_entry)
                    .collect(),
            )
        })
        .collect();

    Ok(Json(HomeResponse::assemble(
        libraries,
        featured,
        continue_watching,
        favorites,
        rows,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{authenticated_test_state, body_json};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::domain::ItemId;
    use mariner_core::models::library::LibraryType;
    use mariner_core::models::media_item::{self, NewMediaItem};
    use mariner_core::models::tv_season::NewTvSeason;
    use mariner_core::models::tv_show::NewTvShow;
    use mariner_core::test_support::now_secs;
    use mariner_core::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
    use tower::util::ServiceExt;

    /// Where the seeded chain's only artwork lives. The home feed resolves the
    /// episode → season → show poster fallback server-side, so each scope pins
    /// a different resolution outcome.
    enum PosterScope {
        Show,
        Season,
        None,
    }

    /// Seed a TV show whose season and episode carry no art of their own, with
    /// the chain's single poster on the show or season row (`None` = art-less
    /// everywhere) — the exact continue-watching shape that used to cost the
    /// client a season + show fetch per episode.
    async fn seed_artless_episode(
        handle: &WriteActorHandle,
        poster: PosterScope,
    ) -> (String, String, ItemId) {
        let t = now_secs();
        let lib = mariner_core::test_support::seed_library(handle, "TV", LibraryType::Tv, "").await;
        let show = mariner_core::test_support::insert_tv_show(
            handle,
            &NewTvShow {
                library_id: lib.id.clone(),
                title: "The Show".to_owned(),
                provider_id: Some("tvdb-1".to_owned()),
                provider: Some("tvdb".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed show");
        let season = mariner_core::test_support::insert_tv_season(
            handle,
            &NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: Some("tvdb-s1".to_owned()),
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("seed season");
        match poster {
            PosterScope::Show => {
                handle
                    .update(
                        WritePriority::Low,
                        TableName::TvShows,
                        vec!["poster_url"],
                        vec![SqlValue::text("https://origin.example/show-poster.jpg")],
                        vec!["id"],
                        vec![SqlValue::text(show.id.to_string())],
                    )
                    .await
                    .expect("give the show a poster");
            }
            PosterScope::Season => {
                handle
                    .update(
                        WritePriority::Low,
                        TableName::TvSeasons,
                        vec!["poster_url"],
                        vec![SqlValue::text("https://origin.example/season-poster.jpg")],
                        vec!["id"],
                        vec![SqlValue::text(season.id.to_string())],
                    )
                    .await
                    .expect("give the season a poster");
            }
            PosterScope::None => {}
        }
        let episode = media_item::insert(
            handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path("/tv/the-show/s01e01.mkv".to_owned())
                .size(1_000)
                .mtime(t)
                .season_id(Some(season.id.clone()))
                .episode_number(Some(1))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("seed episode");
        (show.id.to_string(), season.id.to_string(), episode.id)
    }

    /// PUT a saved playback position so the item lands in continue-watching.
    async fn start_watching(
        state: &crate::AppState,
        token: &str,
        episode_id: &ItemId,
    ) -> StatusCode {
        let playback = crate::routes::playback::router().with_state(state.clone());
        playback
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{episode_id}/playback-state"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        r#"{"position_seconds":300,"duration_seconds":1000}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    async fn get_home_body(state: crate::AppState, token: &str) -> serde_json::Value {
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/home")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        body_json(res).await
    }

    #[tokio::test]
    async fn home_returns_an_empty_but_shaped_feed_for_an_empty_server() {
        let (state, token, _db) = authenticated_test_state().await;
        let body = get_home_body(state, &token).await;
        for key in [
            "libraries",
            "featured",
            "continue_watching",
            "favorites",
            "recently_added",
        ] {
            assert!(body[key].is_array(), "{key} should be an array");
            assert!(
                body[key].as_array().unwrap().is_empty(),
                "{key} should be empty on a fresh server"
            );
        }
    }

    #[tokio::test]
    async fn home_resolves_artless_episode_posters_to_the_show() {
        let (state, token, db) = authenticated_test_state().await;
        let (show_id, season_id, episode_id) =
            seed_artless_episode(&db.handle, PosterScope::Show).await;
        assert_eq!(
            start_watching(&state, &token, &episode_id).await,
            StatusCode::OK
        );

        let body = get_home_body(state, &token).await;
        let row = &body["continue_watching"][0];
        assert_eq!(row["id"], episode_id.to_string());
        assert_eq!(row["season_id"], season_id);
        // The episode and its season carry no art — the response points the
        // card at the show's poster (its artwork-cache route) and marks the
        // chain resolved so the client never walks it again.
        assert_eq!(
            row["poster_url"],
            format!("/api/v1/shows/{show_id}/images/poster")
        );
        // ADR-068 — the backdrop mirrors the resolved poster as its last resort.
        assert_eq!(
            row["backdrop_url"],
            format!("/api/v1/shows/{show_id}/images/poster")
        );
        assert_eq!(row["art_chain_resolved"], true);
        assert_eq!(row["position_seconds"], 300.0);
    }

    #[tokio::test]
    async fn home_resolves_artless_episode_posters_to_the_season() {
        let (state, token, db) = authenticated_test_state().await;
        let (_show_id, season_id, episode_id) =
            seed_artless_episode(&db.handle, PosterScope::Season).await;
        assert_eq!(
            start_watching(&state, &token, &episode_id).await,
            StatusCode::OK
        );

        let body = get_home_body(state, &token).await;
        let row = &body["continue_watching"][0];
        assert_eq!(row["id"], episode_id.to_string());
        // The episode has no art but its season does — the season row is the
        // resolved source, so the season image route is the poster.
        assert_eq!(
            row["poster_url"],
            format!("/api/v1/seasons/{season_id}/images/poster")
        );
        assert_eq!(
            row["backdrop_url"],
            format!("/api/v1/seasons/{season_id}/images/poster")
        );
        assert_eq!(row["art_chain_resolved"], true);
    }

    #[tokio::test]
    async fn home_marks_a_fully_artless_chain_resolved_without_artwork() {
        let (state, token, db) = authenticated_test_state().await;
        let (_show_id, _season_id, episode_id) =
            seed_artless_episode(&db.handle, PosterScope::None).await;
        assert_eq!(
            start_watching(&state, &token, &episode_id).await,
            StatusCode::OK
        );

        let body = get_home_body(state, &token).await;
        let row = &body["continue_watching"][0];
        // Nothing up the chain carries art — poster/backdrop stay null, but
        // the marker still tells the client the chain is exhausted so it never
        // opens the season/show requests that used to resolve to nothing.
        assert!(row["poster_url"].is_null());
        assert!(row["backdrop_url"].is_null());
        assert_eq!(row["art_chain_resolved"], true);
        assert_eq!(row["position_seconds"], 300.0);
    }

    #[tokio::test]
    async fn home_resolves_favorited_episode_posters_like_continue_watching() {
        let (state, token, db) = authenticated_test_state().await;
        let (show_id, _season_id, episode_id) =
            seed_artless_episode(&db.handle, PosterScope::Show).await;

        // Favorite the art-less episode (the rail is a user-action list — it
        // must still surface, with its artwork resolved from the show).
        let admin = state
            .user_service
            .find_by_username("admin")
            .await
            .expect("seeded admin");
        state
            .favorite_service
            .add(admin.id, episode_id.clone(), None)
            .await
            .expect("favorite the episode");

        let body = get_home_body(state, &token).await;
        let favorites = body["favorites"].as_array().unwrap();
        assert_eq!(favorites.len(), 1);
        assert_eq!(favorites[0]["id"], episode_id.to_string());
        assert_eq!(
            favorites[0]["poster_url"],
            format!("/api/v1/shows/{show_id}/images/poster")
        );
        assert_eq!(favorites[0]["art_chain_resolved"], true);
    }
}
