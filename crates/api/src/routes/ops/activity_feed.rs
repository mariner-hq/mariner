//! Activity-feed endpoint: `GET /api/v1/activity-feed` returns the persisted log
//! of recent domain events, newest first, paginated — history for clients that
//! connected to the live SSE stream after an event happened.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::auth::AuthUser;
use crate::routes::dto::{ActivityFeedEntryDto, ActivityFeedResponse};
use axum::extract::{Query, State};
use axum::{Json, Router};
use mariner_core::services::ActivityFeedService;
use serde::Deserialize;

pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/activity-feed", axum::routing::get(list_activity))
}

#[derive(Debug, Deserialize)]
struct ActivityFeedQuery {
    /// 0-based page number.
    page: Option<u64>,
    /// Legacy page size (default 50, zero returns no rows).
    per_page: Option<u64>,
}

/// List recent activity-feed entries, newest first.
#[utoipa::path(
    get,
    path = "/api/v1/activity-feed",
    tag = "events",
    params(
        ("page" = Option<u64>, Query, description = "0-based page number"),
        ("per_page" = Option<u64>, Query, description = "Page size, default 50. Zero returns no rows."),
    ),
    responses(
        (status = 200, description = "Paginated activity feed", body = ActivityFeedResponse),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
async fn list_activity(
    State(service): State<ActivityFeedService>,
    auth: AuthUser,
    Query(query): Query<ActivityFeedQuery>,
) -> Result<Json<ActivityFeedResponse>, ApiError> {
    // Standard users see only their own activity; admins see everything,
    // including system events.
    let viewer = if auth.is_admin() {
        None
    } else {
        Some(&auth.id())
    };
    let (entries, total) = service
        .list(
            query.page.unwrap_or(0),
            query.per_page.unwrap_or(50),
            viewer,
        )
        .await?;
    let items = entries
        .iter()
        .map(ActivityFeedEntryDto::from_entry)
        .collect();
    Ok(Json(ActivityFeedResponse::from_parts(items, total)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use mariner_core::event_subscribers::ActivityFeedSubscriber;
    use mariner_core::events::{LibraryScanned, StreamStarted};
    use mariner_core::scanner::ScanReport;
    use tower::util::ServiceExt;

    async fn test_state_with_subscriber() -> (
        crate::AppState,
        String,
        ActivityFeedSubscriber,
        mariner_core::test_support::TestDb,
    ) {
        let db = mariner_core::test_support::test_db().await;
        let user = mariner_core::test_support::seed_user(&db.handle, "admin", true).await;
        let session = mariner_core::test_support::seed_session(&db.handle, &user.id).await;
        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        // Register the activity-feed subscriber on the same bus the router
        // serves, mirroring the binary crate's wiring.
        let sub = ActivityFeedSubscriber::new(state.activity_feed_service.clone());
        state.events.subscribe(sub.clone());

        (state, session.token, sub, db)
    }

    fn test_app(state: crate::AppState) -> axum::Router {
        router().with_state(state)
    }

    #[tokio::test]
    async fn published_events_appear_in_the_feed() {
        let (state, token, sub, _db) = test_state_with_subscriber().await;
        let app = test_app(state.clone());

        state
            .events
            .publish(&StreamStarted {
                user_id: mariner_core::UserId::new(),
                item_id: mariner_core::ItemId::new(),
                position_seconds: 0.0,
            })
            .await;

        sub.flush().await;

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/activity-feed")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["total"], 1);
        assert_eq!(json["items"][0]["event_name"], "stream.started");
        assert_eq!(json["items"][0]["event_data"]["event"], "stream.started");
    }

    #[tokio::test]
    async fn feed_is_paginated_newest_first() {
        let (state, token, sub, _db) = test_state_with_subscriber().await;
        let app = test_app(state.clone());

        for i in 0..3 {
            state
                .events
                .publish(&LibraryScanned {
                    library_id: mariner_core::LibraryId::new(),
                    report: ScanReport {
                        files_found: i,
                        files_inserted: i,
                        files_skipped: 0,
                        files_updated: 0,
                        files_marked_missing: 0,
                        files_reappeared: 0,
                        files_relinked: 0,
                        issues: Vec::new(),
                    },
                })
                .await;
        }

        sub.flush().await;

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/activity-feed?page=0&per_page=2")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = res.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["total"], 3);
        assert_eq!(json["items"].as_array().unwrap().len(), 2);
        assert_eq!(json["items"][0]["event_data"]["report"]["files_found"], 2);
        assert_eq!(json["items"][1]["event_data"]["report"]["files_found"], 1);
        let empty = app
            .oneshot(
                Request::builder()
                    .uri("/api/v1/activity-feed?per_page=0")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = crate::test_helpers::body_json(empty).await;
        assert_eq!(body["total"], 3);
        assert_eq!(body["items"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn unauthenticated_feed_request_is_rejected() {
        let (state, _token, _sub, _db) = test_state_with_subscriber().await;
        let app = test_app(state);

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/activity-feed")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
}
