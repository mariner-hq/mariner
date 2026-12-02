//! Home feed route — ONE request that carries everything the home page
//! renders.
//!
//! The SPA used to assemble home from several parallel calls (libraries,
//! per-library recent items, continue-watching, favorites). This endpoint
//! replaces those content calls with a single round trip. The composition and
//! the "only presentable content" curation rules live in the core
//! [`HomeService`](mariner_core::services::HomeService); this
//! handler maps the composed domain feed onto DTOs and resolves the
//! episode → season → show poster fallback for the flat item lists
//! (continue-watching, up next, favorites — `art_chain_resolved`), so the
//! client renders them without a single follow-up season/show request.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};

use crate::error::ApiError;
use crate::middleware::AuthUser;
use crate::routes::dto::HomeResponse;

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
        (status = 200, description = "The home feed: featured, continue-watching, up next, favorites, and per-library recent additions", body = HomeResponse),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "home"
)]
pub async fn get_home(
    State(state): State<crate::AppState>,
    auth: AuthUser,
) -> Result<Json<HomeResponse>, ApiError> {
    // One viewer for the whole feed: every rail is scoped exactly like the
    // browse surface it mirrors.
    let viewer = auth.viewer(&state.library_service).await?;
    let feed = state.home_service.compose(&viewer).await?;

    Ok(Json(HomeResponse::from_feed(&feed)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::{authenticated_test_state, body_json};
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::ItemId;
    use mariner_core::LibraryType;
    use mariner_core::NewTvSeason;
    use mariner_core::NewTvShow;
    use mariner_core::services::Viewer;
    use mariner_core::test_support::{now_secs, test_db};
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

    /// Seed a TV show whose season and episodes carry no art of their own,
    /// with the chain's single poster on the show or season row (`None` =
    /// art-less everywhere) — the exact shape that used to cost the client a
    /// season + show fetch per episode.
    async fn seed_artless_episodes(
        handle: &WriteActorHandle,
        poster: PosterScope,
        episode_numbers: &[i64],
    ) -> (String, String, Vec<ItemId>) {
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

        let mut episodes = Vec::with_capacity(episode_numbers.len());
        for &number in episode_numbers {
            let episode = mariner_core::test_support::seed_media_item_with(
                handle,
                &lib.id,
                &format!("/tv/the-show/s01e{number:02}.mkv"),
                mariner_core::test_support::SeedMediaItemOptions {
                    size: 1_000,
                    mtime: t,
                    season_id: Some(season.id.clone()),
                    episode_number: Some(number),
                    album_id: None,
                    track_number: None,
                    created_at: t,
                    updated_at: t,
                },
            )
            .await;
            mariner_core::test_support::insert_media_metadata(
                handle,
                &mariner_core::NewMediaMetadata::builder()
                    .media_item_id(episode.id.clone())
                    .title(format!("Episode {number}"))
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .expect("valid metadata"),
            )
            .await
            .expect("insert metadata");
            episodes.push(episode.id);
        }

        (show.id.to_string(), season.id.to_string(), episodes)
    }

    /// Seed a TV show whose season and episode carry no art of their own, with
    /// the chain's single poster on the show or season row.
    async fn seed_artless_episode(
        handle: &WriteActorHandle,
        poster: PosterScope,
    ) -> (String, String, ItemId) {
        let (show_id, season_id, mut episodes) = seed_artless_episodes(handle, poster, &[1]).await;
        (
            show_id,
            season_id,
            episodes.pop().expect("one seeded episode"),
        )
    }

    /// PUT a saved playback position for an episode.
    async fn save_position(
        state: &crate::AppState,
        token: &str,
        episode_id: &ItemId,
        position_seconds: f64,
    ) -> StatusCode {
        let playback = crate::routes::playback::router().with_state(state.clone());
        playback
            .oneshot(
                Request::builder()
                    .method("PUT")
                    .uri(format!("/api/v1/items/{episode_id}/playback-state"))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"position_seconds":{position_seconds},"duration_seconds":1000}}"#
                    )))
                    .unwrap(),
            )
            .await
            .unwrap()
            .status()
    }

    /// PUT an in-progress position so the item lands in continue-watching.
    async fn start_watching(
        state: &crate::AppState,
        token: &str,
        episode_id: &ItemId,
    ) -> StatusCode {
        save_position(state, token, episode_id, 300.0).await
    }

    /// PUT a finished position (95% of the duration) so the episode leaves
    /// continue-watching and seeds the up-next rail.
    async fn finish_episode(
        state: &crate::AppState,
        token: &str,
        episode_id: &ItemId,
    ) -> StatusCode {
        save_position(state, token, episode_id, 960.0).await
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
            "up_next",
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
    async fn home_offers_the_next_episode_of_a_finished_show() {
        let (state, token, db) = authenticated_test_state().await;
        let (show_id, season_id, episodes) =
            seed_artless_episodes(&db.handle, PosterScope::Show, &[1, 2]).await;
        assert_eq!(
            finish_episode(&state, &token, &episodes[0]).await,
            StatusCode::OK
        );

        let body = get_home_body(state, &token).await;

        // A finished episode leaves continue-watching and becomes the anchor
        // for the show's up-next recommendation.
        assert!(body["continue_watching"].as_array().unwrap().is_empty());
        let row = &body["up_next"][0];
        assert_eq!(row["id"], episodes[1].to_string());
        assert_eq!(row["season_id"], season_id);
        assert_eq!(row["episode_number"], 2);
        // The card's context line comes from the payload: show + season.
        assert_eq!(row["show_title"], "The Show");
        assert_eq!(row["season_number"], 1);
        // Same single-request art contract as the other flat lists.
        assert_eq!(
            row["poster_url"],
            format!("/api/v1/shows/{show_id}/images/poster")
        );
        assert_eq!(row["art_chain_resolved"], true);
        // Up-next entries are not resume positions.
        assert!(row["position_seconds"].is_null());
    }

    #[tokio::test]
    async fn home_omits_up_next_for_in_progress_episodes_only() {
        let (state, token, db) = authenticated_test_state().await;
        let (_show_id, _season_id, episodes) =
            seed_artless_episodes(&db.handle, PosterScope::Show, &[1, 2]).await;
        // Mid-episode, not finished: continue-watching owns the show.
        assert_eq!(
            start_watching(&state, &token, &episodes[0]).await,
            StatusCode::OK
        );

        let body = get_home_body(state, &token).await;
        assert_eq!(body["continue_watching"].as_array().unwrap().len(), 1);
        // Continue-watching episodes carry their show anchor so the card labels
        // them with the show, not a bare episode title.
        let row = &body["continue_watching"][0];
        assert_eq!(row["show_title"], "The Show");
        assert_eq!(row["season_number"], 1);
        assert!(
            body["up_next"].as_array().unwrap().is_empty(),
            "an unfinished episode seeds no up-next row"
        );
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
        // — the backdrop mirrors the resolved poster as its last resort.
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
            .add(&Viewer::admin(admin.id), episode_id.clone())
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

    /// The home favorites rail reads through the same viewer-scoped service as
    /// `/favorites`: a favorite whose library was revoked must not appear on
    /// either surface.
    #[tokio::test]
    async fn home_favorites_rail_is_scoped_to_granted_libraries() {
        let db = test_db().await;
        let granted = mariner_core::test_support::seed_library(
            &db.handle,
            "Granted Movies",
            LibraryType::Movie,
            "",
        )
        .await;
        let hidden = mariner_core::test_support::seed_library(
            &db.handle,
            "Hidden Movies",
            LibraryType::Movie,
            "",
        )
        .await;
        let concealed = mariner_core::test_support::seed_media_item(
            &db.handle,
            &hidden.id,
            "/movies/hidden.mkv",
        )
        .await;
        let visible =
            mariner_core::test_support::seed_media_item(&db.handle, &granted.id, "/movies/ok.mkv")
                .await;
        let t = now_secs();
        for (item, title) in [(&visible.id, "Visible"), (&concealed.id, "Concealed")] {
            mariner_core::test_support::insert_media_metadata(
                &db.handle,
                &mariner_core::NewMediaMetadata::builder()
                    .media_item_id(item.clone())
                    .title(title.to_owned())
                    .created_at(t)
                    .updated_at(t)
                    .build()
                    .expect("valid metadata"),
            )
            .await
            .expect("insert metadata");
        }

        let (state, token) =
            crate::test_helpers::standard_user_state(&db, std::slice::from_ref(&granted.id), None)
                .await;
        let user_id = state
            .auth_service
            .validate_session(&token)
            .await
            .expect("session")
            .user
            .id;
        for item in [&visible.id, &concealed.id] {
            mariner_core::models::favorite::add(
                &db.pool,
                &db.handle,
                user_id.clone(),
                item.clone(),
            )
            .await
            .expect("seed favorite");
        }

        let body = get_home_body(state, &token).await;
        let favorites = body["favorites"].as_array().unwrap();
        let ids: Vec<_> = favorites
            .iter()
            .map(|item| item["id"].as_str().unwrap_or_default())
            .collect();
        assert!(
            !ids.contains(&concealed.id.to_string().as_str()),
            "a revoked library's favorite must not reach the home rail: {ids:?}"
        );
        assert!(ids.contains(&visible.id.to_string().as_str()));
    }
}
