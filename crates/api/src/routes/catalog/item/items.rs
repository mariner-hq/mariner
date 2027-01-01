//! Item detail endpoint — single media item with merged effective metadata.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::{AuthUser, require_admin};
use crate::routes::dto::{ItemResponse, PaginatedLibraryItemsResponse};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use mariner_core::ItemId;
use mariner_core::parental::ContentRestriction;
use mariner_core::services::ItemService;

// Used in #[utoipa::path] — not referenced in non-macro Rust code.
#[allow(unused_imports)]
use crate::error::ErrorBody as _;

/// Routes for the items resource.
pub fn router() -> Router<crate::AppState> {
    Router::new()
        .route("/api/v1/items/:id", get(get_item).delete(delete_item))
        .route("/api/v1/items/:id/related", get(related_movies))
}

/// Up to 20 related local movies, ranked by franchise, leading cast and
/// genre affinity with original country and language. The total describes
/// this bounded rail. Insufficient evidence yields an empty items array.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}/related",
    params(("id" = String, Path, description = "Source movie id")),
    responses(
        (status = 200, description = "Ranked movie summaries", body = PaginatedLibraryItemsResponse),
        (status = 401, description = "Authentication required", body = ErrorBody),
        (status = 404, description = "Movie unavailable", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "items"
)]
pub async fn related_movies(
    State(state): State<crate::AppState>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<PaginatedLibraryItemsResponse>, ApiError> {
    let viewer = auth.viewer(&state.library_service).await?;
    let result = state
        .browse_service
        .related_movies(
            &ItemId::parse_str(&id)?,
            &viewer,
            auth.profile.max_content_rating.as_deref(),
        )
        .await?;
    Ok(Json(PaginatedLibraryItemsResponse::from_result_localized(
        result,
        &auth.ui_language,
    )))
}

/// Get a single media item with its effective metadata.
///
/// Returns the item's raw fields (path, size, etc.) together with merged
/// effective metadata from the provider and any manual overrides.
#[utoipa::path(
    get,
    path = "/api/v1/items/{id}",
    responses(
        (status = 200, description = "Item details with effective metadata", body = ItemResponse),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 500, description = "Internal server error", body = ErrorBody),
    ),
    tag = "items"
)]
pub async fn get_item(
    State(service): State<ItemService>,
    State(playback): State<mariner_core::services::PlaybackService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<ItemResponse>, ApiError> {
    let restriction = ContentRestriction::for_session(
        auth.is_admin(),
        auth.profile.max_content_rating.as_deref(),
        auth.pin_override_active,
    );
    let enriched = service
        .get_item(
            ItemId::parse_str(&id)?,
            restriction.as_ref(),
            Some(auth.id()),
            auth.is_admin(),
        )
        .await?;
    let mut response = ItemResponse::from_enriched_localized(&enriched, &auth.ui_language);
    let viewer = auth.id();
    let current = playback.watched_detail(&viewer, &enriched.item).await?;
    response.watched = Some(crate::routes::dto::WatchedDetailResponse::from_snapshot(
        current.as_ref(),
        &viewer,
    ));
    // Trailers and companies are detail-only: lists leave them empty to avoid per-item queries.
    let item_id = enriched.item.id.clone();
    response.trailers = service
        .trailers_for_item(item_id.clone())
        .await?
        .iter()
        .map(crate::routes::dto::TrailerSummary::from_trailer)
        .collect();
    response.companies = service
        .companies_for_item(item_id)
        .await?
        .iter()
        .map(crate::routes::dto::CompanySummary::from_company)
        .collect();
    Ok(Json(response))
}

/// Delete a media item — DB rows and server-owned caches only; the media
/// file on disk is never touched (a rescan re-imports it). Admin only.
#[utoipa::path(
    delete,
    path = "/api/v1/items/{id}",
    params(
        ("id" = String, Path, description = "Media item ID"),
    ),
    responses(
        (status = 204, description = "Item deleted"),
        (status = 404, description = "Item not found", body = ErrorBody),
        (status = 422, description = "Invalid id", body = ErrorBody),
        (status = 403, description = "Admin only", body = ErrorBody),
    ),
    tag = "items"
)]
pub async fn delete_item(
    State(service): State<ItemService>,
    auth: AuthUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    require_admin(&auth)?;
    service.delete(ItemId::parse_str(&id)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_helpers::authenticated_test_state;
    use crate::test_helpers::body_json;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use mariner_core::LibraryType;
    use mariner_core::NewCollectionItem;
    use mariner_core::NewDownload;
    use mariner_core::NewMediaMetadata;
    use mariner_core::services::ItemService;
    use mariner_core::test_support::{
        SeedMediaItemOptions, credit_as_cast, now_secs, seed_collection, seed_library,
        seed_media_item, seed_media_item_with, seed_media_metadata, seed_metadata_override,
        seed_person, seed_playback_state, test_db,
    };
    use mariner_core::{NewShareToken, ShareScope};
    use tower::util::ServiceExt;

    async fn count(pool: &sqlx::SqlitePool, sql: &'static str) -> i64 {
        sqlx::query_scalar::<_, i64>(sql)
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    #[ignore = "opt-in 10k movie, 50k credit and 80k genre end-to-end benchmark"]
    async fn related_movies_dense_restricted_route() {
        let db = test_db().await;
        mariner_core::test_support::seed_dense_movie_affinity(&db).await;
        let library =
            mariner_core::LibraryId::parse_str("00000000-0000-4000-8000-000000000000").unwrap();
        let (state, token) =
            crate::test_helpers::standard_user_state(&db, &[library], Some("PG")).await;
        let app = router().with_state(state);
        for _ in 0..3 {
            let request = Request::builder()
                .uri("/api/v1/items/00000000-0000-4000-8000-000000000001/related")
                .header("cookie", format!("mariner_session={token}"))
                .body(Body::empty())
                .unwrap();
            let start = std::time::Instant::now();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let body = body_json(response).await;
            eprintln!(
                "10k dense restricted authenticated request: {:?}",
                start.elapsed()
            );
            assert_eq!(body["total"], 3);
            for (index, title) in ["/2", "/3", "/4"].iter().enumerate() {
                assert_eq!(body["items"][index]["item"]["title"], *title);
            }
        }
    }

    #[tokio::test]
    async fn related_movies_gate_seed_and_cards_by_grants_rating_and_kind() {
        use mariner_core::test_support::{
            SeedMediaMetadata, seed_genre, seed_media_metadata_with, tag_genre,
        };
        let db = test_db().await;
        let movies = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let hidden = seed_library(&db.handle, "Private", LibraryType::Movie, "").await;
        let music = seed_library(&db.handle, "Music", LibraryType::Music, "").await;
        let genres = [
            seed_genre(&db.handle, "Action").await,
            seed_genre(&db.handle, "Thriller").await,
        ];
        let mut ids = Vec::new();
        for (lib, title, rating) in [
            (&movies, "Seed", "G"),
            (&movies, "Visible", "PG"),
            (&movies, "Restricted", "R"),
            (&hidden, "Secret", "G"),
            (&music, "Song", "G"),
            (&movies, "  ", "G"),
        ] {
            let item = seed_media_item(&db.handle, &lib.id, &format!("/{title}.mkv")).await;
            seed_media_metadata_with(
                &db.handle,
                &item.id,
                title,
                SeedMediaMetadata {
                    content_rating: Some(rating.into()),
                    ..Default::default()
                },
            )
            .await;
            for genre in &genres {
                tag_genre(
                    &db.handle,
                    &mariner_core::NewMediaItemGenre {
                        media_item_id: item.id.clone(),
                        genre_id: genre.id.clone(),
                        created_at: now_secs(),
                    },
                )
                .await
                .unwrap();
            }
            ids.push(item.id);
        }
        let (state, token) =
            crate::test_helpers::standard_user_state(&db, &[movies.id, music.id], Some("PG")).await;
        let app = router().with_state(state);
        let request = |id: &ItemId, cookie: &str| {
            Request::builder()
                .uri(format!("/api/v1/items/{id}/related"))
                .header("cookie", format!("mariner_session={cookie}"))
                .body(Body::empty())
                .unwrap()
        };
        let response = app.clone().oneshot(request(&ids[0], &token)).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = body_json(response).await;
        assert_eq!(body["total"], 1);
        assert_eq!(body["items"][0]["kind"], "movie");
        assert_eq!(body["items"][0]["item"]["id"], ids[1].as_str());
        for id in &ids[2..] {
            let response = app.clone().oneshot(request(id, &token)).await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
        let response = app.oneshot(request(&ids[0], "invalid")).await.unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn delete_item_requires_admin() {
        let (state, _token, _db) = authenticated_test_state().await;
        let standard = mariner_core::test_support::seed_user(&_db.handle, "standard", false).await;
        let standard_token = state
            .auth_service
            .create_session(standard.id)
            .await
            .unwrap();
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={standard_token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn delete_item_removes_every_dependent_row_and_caches() {
        let db = test_db().await;
        let media_dir = tempfile::tempdir().expect("media tempdir");
        let media_file = media_dir.path().join("example_title.mkv");
        std::fs::write(&media_file, b"real media bytes").expect("write media file");

        let subtitle_dir = tempfile::tempdir().expect("subtitle tempdir");
        let trickplay_dir = tempfile::tempdir().expect("trickplay tempdir");
        let download_dir = tempfile::tempdir().expect("download tempdir");
        let images_dir = tempfile::tempdir().expect("images tempdir");
        let remux_dir = tempfile::tempdir().expect("remux tempdir");

        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        state = state.with_item_service(
            ItemService::new(db.pool.clone())
                .with_cache_cleaner(mariner_core::services::CacheCleaner::new(
                    subtitle_dir.path().to_path_buf(),
                    trickplay_dir.path().to_path_buf(),
                    images_dir.path().to_path_buf(),
                    remux_dir.path().to_path_buf(),
                ))
                .with_write_actor(db.handle.clone()),
        );
        let admin = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(admin.id.clone())
            .await
            .expect("create session");

        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, &media_file.to_string_lossy()).await;
        seed_media_metadata(&db.handle, &item.id, "Example Title").await;
        seed_metadata_override(&db.handle, &item.id, "title", "Example Title (2010)").await;
        mariner_core::models::favorite::add(
            &db.pool,
            &db.handle,
            admin.id.clone(),
            item.id.clone(),
        )
        .await
        .expect("add favorite");
        seed_playback_state(&db.handle, &db.pool, &admin.id, &item.id, 10.0, 100.0).await;
        let collection = seed_collection(&db.handle, &admin.id, "Faves").await;
        mariner_core::models::collection::add_item(
            &db.handle,
            &NewCollectionItem {
                collection_id: collection.id,
                media_item_id: Some(item.id.clone()),
                show_id: None,
                created_at: now_secs(),
            },
        )
        .await
        .expect("add collection item");
        mariner_core::models::share_token::insert(
            &db.handle,
            &NewShareToken {
                id: mariner_core::ShareTokenId::new(),
                token: mariner_core::DownloadId::new().to_string(),
                scope: ShareScope::Item,
                library_id: None,
                item_id: Some(item.id.clone()),
                created_by: admin.id.clone(),
                created_at: now_secs(),
                expires_at: None,
            },
        )
        .await
        .expect("insert share token");

        let t = now_secs();
        let dl_path = download_dir.path().join("cached.mp4");
        std::fs::write(&dl_path, b"cached bytes").expect("write cached file");
        let dl_id = mariner_core::DownloadId::new();
        mariner_core::models::download::insert(
            &db.handle,
            &NewDownload {
                id: dl_id.clone(),
                user_id: admin.id.clone(),
                media_item_id: item.id.clone(),
                job_id: None,
                device_id: None,
                device_label: Some("phone-a".to_owned()),
                requested_session_id: None,
                tier_name: "720p".to_owned(),
                width: 1280,
                height: 720,
                video_bitrate_kbps: 2800,
                container: "mp4".to_owned(),
                video_codec: "h264".to_owned(),
                audio_codec: "aac".to_owned(),
                subtitle_track_id: None,
                hdr: false,
                delivered_mode: "sdr".to_owned(),
                rendition_hash: "hash".to_owned(),
                estimated_bytes: 12,
                created_at: t,
                expires_at: t + 86400,
            },
        )
        .await
        .expect("insert download");
        mariner_core::models::download::mark_ready(
            &db.handle,
            &dl_id,
            &dl_path.to_string_lossy(),
            12,
            t,
            t + 86400,
        )
        .await
        .expect("mark ready");

        let subtitle_file = subtitle_dir.path().join(item.id.to_string()).join("1.vtt");
        std::fs::create_dir_all(subtitle_file.parent().unwrap()).unwrap();
        std::fs::write(&subtitle_file, b"WEBVTT").unwrap();
        let trickplay_file = trickplay_dir
            .path()
            .join(item.id.to_string())
            .join("sprite.jpg");
        std::fs::create_dir_all(trickplay_file.parent().unwrap()).unwrap();
        std::fs::write(&trickplay_file, b"jpg").unwrap();

        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/items/{}", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);

        assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM media_items").await, 0);
        assert_eq!(
            count(&db.pool, "SELECT COUNT(*) FROM media_metadata").await,
            0
        );
        assert_eq!(
            count(&db.pool, "SELECT COUNT(*) FROM metadata_overrides").await,
            0
        );
        assert_eq!(
            count(&db.pool, "SELECT COUNT(*) FROM share_tokens").await,
            0
        );
        assert_eq!(
            count(&db.pool, "SELECT COUNT(*) FROM user_favorites").await,
            0
        );
        assert_eq!(
            count(&db.pool, "SELECT COUNT(*) FROM playback_state").await,
            0
        );
        assert_eq!(
            count(&db.pool, "SELECT COUNT(*) FROM collection_items").await,
            0
        );
        assert_eq!(count(&db.pool, "SELECT COUNT(*) FROM downloads").await, 0);

        // Caches are removed by a detached background task, so poll for teardown
        // instead of asserting right after the 204; the media file is never touched.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if !dl_path.exists() && !subtitle_file.exists() && !trickplay_file.exists() {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "server-owned caches should be cleaned up (background task)"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        assert!(!dl_path.exists(), "download cache removed");
        assert!(!subtitle_file.exists(), "subtitle cache removed");
        assert!(!trickplay_file.exists(), "trickplay cache removed");
        assert!(media_file.exists(), "media file never touched");
        assert!(
            count(&db.pool, "SELECT COUNT(*) FROM collections").await == 1,
            "collection survives"
        );
        assert!(
            mariner_core::models::media_item::find_by_id(&db.pool, item.id.clone())
                .await
                .is_err(),
            "item row gone"
        );
    }

    #[tokio::test]
    async fn delete_item_missing_returns_404() {
        let (state, token, _db) = authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn watched_detail_matches_standalone_tv_and_music_policy() {
        let (state, token, db) = authenticated_test_state().await;
        let app = crate::routes::router().with_state(state);
        for (name, kind, eligible) in [
            ("Standalone", LibraryType::Tv, true),
            ("Music", LibraryType::Music, false),
        ] {
            let lib = seed_library(&db.handle, name, kind, "").await;
            let item = seed_media_item(&db.handle, &lib.id, &format!("/{name}.mp4")).await;
            assert!(item.season_id.is_none());
            let path = format!("/api/v1/items/{}", item.id);
            let request = |uri: &str| {
                Request::builder()
                    .uri(uri)
                    .header("cookie", format!("mariner_session={token}"))
            };
            let detail = async || {
                body_json(
                    app.clone()
                        .oneshot(request(&path).body(Body::empty()).unwrap())
                        .await
                        .unwrap(),
                )
                .await
            };
            let initial = detail().await;
            let sync = format!("{path}/playback-sync");
            let current = body_json(
                app.clone()
                    .oneshot(request(&sync).body(Body::empty()).unwrap())
                    .await
                    .unwrap(),
            )
            .await;
            let change = async |intent: &str, revision: i64| {
                let body = serde_json::json!({
                    "intent": intent,
                    "mutation_id": mariner_core::PlaybackMutationId::new(),
                    "base_revision": revision,
                    "expected_viewer": current["viewer_id"]
                });
                app.clone()
                    .oneshot(
                        request(&sync)
                            .method("PUT")
                            .header("content-type", "application/json")
                            .body(Body::from(body.to_string()))
                            .unwrap(),
                    )
                    .await
                    .unwrap()
            };
            let put = change("watched", 0).await;
            assert_eq!(
                put.status(),
                if eligible {
                    StatusCode::OK
                } else {
                    StatusCode::UNPROCESSABLE_ENTITY
                }
            );
            assert_eq!(initial["watched"]["eligible"], eligible);
            if eligible {
                assert_eq!(initial["watched"]["snapshot"], current);
                let after = detail().await;
                let snapshot = &after["watched"]["snapshot"];
                assert_eq!(snapshot["revision"], 1);
                assert_eq!(snapshot["state"]["completed"], true);
                assert_eq!(snapshot["state"]["duration_seconds"], 0.0);
                assert!(snapshot.get("launch_id").is_none());
                assert_eq!(change("reset", 1).await.status(), StatusCode::OK);
                let reset = detail().await;
                assert_eq!(reset["watched"]["snapshot"]["revision"], 2);
                assert!(reset["watched"]["snapshot"]["state"].is_null());
            } else {
                assert!(initial["watched"]["snapshot"].is_null());
            }
        }
    }

    #[tokio::test]
    async fn get_item_returns_item_with_metadata() {
        let (state, token, _db) = authenticated_test_state().await;

        let lib =
            mariner_core::test_support::seed_library(&_db.handle, "Movies", LibraryType::Movie, "")
                .await;

        let t = now_secs();
        let item = seed_media_item_with(
            &_db.handle,
            &lib.id,
            "/movies/example_title.mkv",
            SeedMediaItemOptions {
                size: 2_000_000_000,
                ..Default::default()
            },
        )
        .await;

        mariner_core::test_support::insert_media_metadata(
            &_db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Example Title".to_owned())
                .year(Some(2010))
                .runtime(Some(148))
                .overview(Some("A thief who steals corporate secrets...".to_owned()))
                .poster_url(None)
                .provider_id(Some("tmdb-27205".to_owned()))
                .provider(Some("tmdb".to_owned()))
                .release_date(Some("2010-07-16".to_owned()))
                .vote_average(Some(8.369))
                .vote_count(Some(35678))
                .content_rating(Some("PG-13".to_owned()))
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaMetadata"),
        )
        .await
        .expect("seed metadata");
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;

        assert_eq!(body["id"], item.id.to_string());
        assert_eq!(body["library_id"], lib.id.to_string());
        assert_eq!(body["path"], "/movies/example_title.mkv");
        assert_eq!(body["size"], 2_000_000_000);

        assert_eq!(body["title"], "Example Title");
        assert_eq!(body["year"], 2010);
        assert_eq!(body["runtime"], 148);
        assert_eq!(body["overview"], "A thief who steals corporate secrets...");
        assert!(body["poster_url"].is_null());
        assert_eq!(body["provider_id"], "tmdb-27205");
        assert_eq!(body["provider"], "tmdb");
        assert_eq!(body["release_date"], "2010-07-16");
        assert!((body["vote_average"].as_f64().unwrap() - 8.369).abs() < 0.001);
        assert_eq!(body["vote_count"], 35678);
        assert_eq!(body["content_rating"], "PG-13");
        assert!(!body["has_overrides"].as_bool().unwrap());
        assert!(body["genres"].is_array());
        assert!(body["cast"].is_array());
        assert!(body["crew"].is_array());
    }

    #[tokio::test]
    async fn get_item_returns_404_for_nonexistent_id() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/00000000-0000-4000-8000-000000000000")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::NOT_FOUND);
        let body = body_json(res).await;
        assert_eq!(body["code"], "not_found");
        assert!(
            body["message"]
                .as_str()
                .unwrap()
                .contains("00000000-0000-4000-8000-000000000000")
        );
    }

    #[tokio::test]
    async fn get_item_returns_422_for_malformed_id() {
        let (state, token, _db) = crate::test_helpers::authenticated_test_state().await;
        let app = router().with_state(state);

        // A non-UUID segment is a 422, not a 404 — ids are validated at the boundary.
        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/items/not-a-uuid")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = body_json(res).await;
        assert_eq!(body["code"], "unprocessable_entity");
        assert!(body["message"].as_str().unwrap().contains("not-a-uuid"));
    }

    #[tokio::test]
    async fn get_item_returns_null_metadata_when_no_metadata_row() {
        let (state, token, _db) = authenticated_test_state().await;

        let lib =
            mariner_core::test_support::seed_library(&_db.handle, "Movies", LibraryType::Movie, "")
                .await;

        let item = seed_media_item_with(
            &_db.handle,
            &lib.id,
            "/movies/unknown.mkv",
            SeedMediaItemOptions {
                size: 500_000_000,
                ..Default::default()
            },
        )
        .await;
        let app = router().with_state(state);

        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert!(body["title"].is_null());
        assert!(!body["has_overrides"].as_bool().unwrap());
        assert!(body["genres"].is_array());
        assert!(body["cast"].is_array());
        assert!(body["crew"].is_array());
    }
    #[tokio::test]
    async fn item_title_and_overview_follow_viewer_language_with_english_fallback() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/got.mkv").await;
        seed_media_metadata(&db.handle, &item.id, "Game of Thrones").await;
        let t = now_secs();
        for (language, field, value) in [
            ("ar", "title", "صراع العروش"),
            ("ar", "overview", "نظرة عامة"),
            ("fr", "title", "Le Trône de fer"),
        ] {
            use mariner_core::write_actor::{SqlValue, TableName, WritePriority};
            db.handle
                .insert(
                    WritePriority::Low,
                    TableName::MetadataTranslations,
                    vec![
                        "entity_type",
                        "entity_id",
                        "language",
                        "field",
                        "value",
                        "normalized_value",
                        "source",
                        "created_at",
                        "updated_at",
                    ],
                    vec![
                        SqlValue::text("movie"),
                        SqlValue::text(item.id.to_string()),
                        SqlValue::text(language),
                        SqlValue::text(field),
                        SqlValue::text(value),
                        SqlValue::text(mariner_core::normalize_name(value)),
                        SqlValue::text("tmdb"),
                        SqlValue::integer(t),
                        SqlValue::integer(t),
                    ],
                )
                .await
                .expect("seed translation");
        }
        let app = router().with_state(state);

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("accept-language", "ar-SA,ar;q=0.9")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["title"], "صراع العروش");
        assert_eq!(body["overview"], "نظرة عامة");

        // A viewer language without a stored translation falls back to English.
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("accept-language", "de-DE")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["title"], "Game of Thrones");
    }

    #[tokio::test]
    async fn manual_override_wins_over_translation_for_providerless_item() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/manual.mkv").await;
        seed_metadata_override(&db.handle, &item.id, "title", "Manual Title").await;
        let t = now_secs();
        use mariner_core::write_actor::{SqlValue, TableName, WritePriority};
        db.handle
            .insert(
                WritePriority::Low,
                TableName::MetadataTranslations,
                vec![
                    "entity_type",
                    "entity_id",
                    "language",
                    "field",
                    "value",
                    "normalized_value",
                    "source",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    SqlValue::text("movie"),
                    SqlValue::text(item.id.to_string()),
                    SqlValue::text("ar"),
                    SqlValue::text("title"),
                    SqlValue::text("مترجم"),
                    SqlValue::text(mariner_core::normalize_name("مترجم")),
                    SqlValue::text("tmdb"),
                    SqlValue::integer(t),
                    SqlValue::integer(t),
                ],
            )
            .await
            .expect("seed translation");
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("accept-language", "ar")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(
            body["title"], "Manual Title",
            "manual title override must not be shadowed by a translation"
        );
    }

    #[tokio::test]
    async fn cast_names_follow_viewer_language_from_person_translations() {
        let (state, token, db) = authenticated_test_state().await;
        let lib = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = seed_media_item(&db.handle, &lib.id, "/movies/actor.mkv").await;
        seed_media_metadata(&db.handle, &item.id, "Actor Film").await;
        let person = seed_person(&db.handle, "Salloum Haddad").await;
        credit_as_cast(
            &db.handle,
            &mariner_core::NewMediaItemCast {
                media_item_id: item.id.clone(),
                person_id: person.id.clone(),
                character_name: Some("Lead".into()),
                billing_order: Some(0),
                created_at: now_secs(),
            },
        )
        .await
        .expect("cast");
        let t = now_secs();
        use mariner_core::write_actor::{SqlValue, TableName, WritePriority};
        db.handle
            .insert(
                WritePriority::Low,
                TableName::PersonTranslations,
                vec![
                    "person_id",
                    "language",
                    "field",
                    "value",
                    "normalized_value",
                    "source",
                    "created_at",
                    "updated_at",
                ],
                vec![
                    SqlValue::text(person.id.to_string()),
                    SqlValue::text("ar"),
                    SqlValue::text("name"),
                    SqlValue::text("سلوم حداد"),
                    SqlValue::text(mariner_core::normalize_name("سلوم حداد")),
                    SqlValue::text("tmdb"),
                    SqlValue::integer(t),
                    SqlValue::integer(t),
                ],
            )
            .await
            .expect("person translation");
        let app = router().with_state(state);
        let res = app
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/items/{}", item.id))
                    .header("cookie", format!("mariner_session={token}"))
                    .header("accept-language", "ar")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body = body_json(res).await;
        assert_eq!(body["cast"][0]["name"], "سلوم حداد");
    }
}
