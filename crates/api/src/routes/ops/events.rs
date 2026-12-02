//! Server-sent events endpoint.
//!
//! `GET /api/v1/events` streams the events visible to the authenticated
//! viewer via a shared `tokio::sync::broadcast` channel. The [`SseSubscriber`]
//! (registered on the EventBus in the binary crate) pushes serialized
//! [`EventEnvelope`]s onto the channel; this endpoint filters each envelope
//! against the connection's viewer and fans it out to one receiver per client.
//! The stream is live-only — history lives in the activity-feed endpoint.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::auth::AuthUser;
use axum::Router;
use axum::extract::State;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use mariner_core::events::EventEnvelope;
use std::convert::Infallible;
use tokio::sync::broadcast::error::RecvError;

pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/events", axum::routing::get(events))
}

/// Stream the events visible to the authenticated viewer.
///
/// Each SSE message carries the event name in the `event:` field and the
/// serialized event (including its `event` field) in `data:`. The server
/// filters every envelope against the viewer: admin-only events never reach a
/// non-admin, and a user-scoped event only reaches its recipient.
///
/// Events are invalidation HINTS, not a durable log: a client that falls
/// behind the broadcast buffer receives one `error` event and the stream
/// closes; on reconnect it must refetch the authoritative REST snapshots.
///
/// Concurrency is bounded: each stream holds one of the server's 64
/// subscriber slots until it ends, and a request arriving at the cap is
/// refused with `503` + `Retry-After` rather than opening another stream.
#[utoipa::path(
    get,
    path = "/api/v1/events",
    tag = "events",
    responses(
        (status = 200, description = "Viewer-scoped server-sent event stream", content_type = "text/event-stream"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
        (status = 503, description = "Too many concurrent event streams; retry after the `Retry-After` delay (seconds)", body = ErrorBody),
    )
)]
pub async fn events(
    auth: AuthUser,
    State(state): State<crate::AppState>,
) -> Result<Sse<impl futures::Stream<Item = Result<SseEvent, Infallible>>>, ApiError> {
    // The stream now carries a viewer context, so the per-event audience is
    // the authorization boundary (S5). Admin-only events stay hidden from
    // non-admins; party presence is authenticated-only; user-scoped events
    // are matched by id. The default for a new event is admin-only.
    let viewer_id = auth.id();
    let is_admin = auth.is_admin();

    // Reserve a subscriber slot before subscribing to the channel. The permit
    // rides in the stream state, so it is released when the stream ends for
    // ANY reason — lag-close, server shutdown, or client disconnect.
    let permit = state
        .sse_subscribers
        .try_acquire(&viewer_id)
        .ok_or_else(|| {
            ApiError::SubscriberLimitReached(format!(
                "too many concurrent event streams; retry in {}s",
                crate::SSE_RETRY_AFTER_SECONDS
            ))
        })?;

    let stream = futures::stream::unfold(
        SubscriberStream {
            rx: Some(state.event_broadcast.subscribe()),
            viewer_id,
            is_admin,
            _permit: permit,
        },
        |mut subscriber| async move {
            loop {
                let received = match subscriber.rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    // The stream already ended (lag error emitted); stop here.
                    None => return None,
                };
                match received {
                    // The envelope carries the name and audience alongside the
                    // payload, so neither the route nor the client re-parses
                    // JSON to route it.
                    Ok(envelope) => {
                        if !envelope.visible_to(&subscriber.viewer_id, subscriber.is_admin) {
                            // Not for this viewer — keep the connection open
                            // and wait for the next event.
                            continue;
                        }
                        let event = SseEvent::default()
                            .data(envelope.payload)
                            .event(envelope.name);
                        return Some((Ok::<_, Infallible>(event), subscriber));
                    }
                    Err(RecvError::Lagged(skipped)) => {
                        // The client fell behind the bounded buffer. End the
                        // stream with an explicit error event so it reconnects
                        // with a fresh receiver instead of showing a silent gap.
                        let event = SseEvent::default()
                            .event("error")
                            .data(format!("lagged behind by {skipped} events; reconnect"));
                        subscriber.rx = None;
                        return Some((Ok::<_, Infallible>(event), subscriber));
                    }
                    Err(RecvError::Closed) => return None,
                }
            }
        },
    );

    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

/// State carried by the SSE stream: the broadcast receiver (cleared after a
/// lag error so the next poll ends the stream), the viewer used to filter
/// each envelope, and the subscriber permit held for the stream's lifetime.
struct SubscriberStream {
    rx: Option<tokio::sync::broadcast::Receiver<EventEnvelope>>,
    viewer_id: mariner_core::UserId,
    is_admin: bool,
    /// Not read — held purely for its `Drop` (releases the global and
    /// per-account subscriber slots).
    _permit: crate::SsePermit,
}

#[cfg(test)]
mod tests {
    use crate::create_router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use futures::StreamExt;
    use mariner_core::event_subscribers::SseSubscriber;
    use mariner_core::events::{EventEnvelope, StreamStarted};
    use tower::util::ServiceExt;

    async fn test_state_with_subscriber()
    -> (crate::AppState, String, mariner_core::test_support::TestDb) {
        let db = mariner_core::test_support::test_db().await;
        let user = mariner_core::test_support::seed_user(&db.handle, "admin", true).await;
        let session = mariner_core::test_support::seed_session(&db.handle, &user.id).await;
        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        // Mirror the binary crate's wiring: the SSE subscriber pushes onto
        // the channel the route reads from.
        let (tx, _) =
            tokio::sync::broadcast::channel(mariner_core::event_subscribers::SSE_CHANNEL_CAPACITY);
        state.event_broadcast = tx.clone();
        state.events.subscribe(SseSubscriber::new(tx));

        (state, session.token, db)
    }

    #[tokio::test]
    async fn unauthenticated_events_request_is_rejected() {
        let (state, _token, _db) = test_state_with_subscriber().await;
        let app = create_router(state, Vec::new());

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/events")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    /// A signed-in non-admin with the SSE subscriber wired, plus their id.
    async fn standard_viewer_state_with_subscriber() -> (
        crate::AppState,
        String,
        mariner_core::UserId,
        mariner_core::test_support::TestDb,
    ) {
        let db = mariner_core::test_support::test_db().await;
        let user = mariner_core::test_support::seed_user(&db.handle, "viewer", false).await;
        let session = mariner_core::test_support::seed_session(&db.handle, &user.id).await;
        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let (tx, _) =
            tokio::sync::broadcast::channel(mariner_core::event_subscribers::SSE_CHANNEL_CAPACITY);
        state.event_broadcast = tx.clone();
        state.events.subscribe(SseSubscriber::new(tx));
        (state, session.token, user.id, db)
    }

    fn download_hint(
        owner: mariner_core::UserId,
        download_id: mariner_core::DownloadId,
    ) -> mariner_core::events::DownloadUpdated {
        mariner_core::events::DownloadUpdated {
            owner,
            download_id,
            status: "preparing".to_owned(),
            progress: Some(mariner_core::events::DownloadProgress::new(
                1_000,
                Some(2_000),
                "us",
                None,
            )),
            waiting_reason: None,
            file_size: None,
            error: None,
        }
    }

    /// A `User(owner)` download hint reaches exactly its owner: another
    /// account's hint is filtered out of the same connection, and the payload
    /// never carries the recipient identity.
    #[tokio::test]
    async fn download_events_are_owner_scoped_on_the_viewer_stream() {
        let (state, token, viewer, _db) = standard_viewer_state_with_subscriber().await;
        let app = create_router(state.clone(), Vec::new());

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/events")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let mut data = res.into_body().into_data_stream();

        // Another account's download must be filtered; the viewer's own hint
        // must be the first frame that arrives.
        let stranger_download = mariner_core::DownloadId::new();
        state
            .events
            .publish(&download_hint(
                mariner_core::UserId::new(),
                stranger_download.clone(),
            ))
            .await;
        let own_download = mariner_core::DownloadId::new();
        state
            .events
            .publish(&download_hint(viewer.clone(), own_download.clone()))
            .await;

        let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), data.next())
            .await
            .expect("timed out waiting for the owner's hint")
            .expect("stream ended before the owner's hint arrived")
            .expect("SSE body read error");
        let text = String::from_utf8_lossy(&chunk);
        assert!(text.contains("event: download.updated"), "got: {text}");
        assert!(
            text.contains(&own_download.to_string()),
            "the owner's own hint must arrive: {text}"
        );
        assert!(
            !text.contains(&stranger_download.to_string()),
            "another account's download leaked: {text}"
        );
        assert!(
            !text.contains(viewer.as_str()),
            "the payload must not carry the recipient identity: {text}"
        );
    }

    #[tokio::test]
    async fn non_admin_receives_authenticated_events_but_not_admin_events() {
        let db = mariner_core::test_support::test_db().await;
        let (state, token) = crate::test_helpers::standard_user_state(&db, &[], None).await;
        let app = create_router(state.clone(), Vec::new());

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/events")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(res.headers()["content-type"], "text/event-stream");
        let mut data = res.into_body().into_data_stream();

        // An admin-only event must be filtered, then the public one must be
        // the first frame this viewer sees — proving the filter skipped the
        // admin frame instead of closing the stream.
        let _ = state.event_broadcast.send(EventEnvelope::new(
            "stream.started",
            mariner_core::events::EventAudience::Admin,
            r#"{"event":"stream.started"}"#,
        ));
        let _ = state.event_broadcast.send(EventEnvelope::new(
            "party.created",
            mariner_core::events::EventAudience::Authenticated,
            r#"{"event":"party.created","party_id":"p-1","state":"lobby"}"#,
        ));

        let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), data.next())
            .await
            .expect("timed out waiting for the public event")
            .expect("stream ended before the public event arrived")
            .expect("SSE body read error");
        let text = String::from_utf8_lossy(&chunk);
        assert!(text.contains("event: party.created"), "got: {text}");
        assert!(
            !text.contains("stream.started"),
            "admin event leaked: {text}"
        );
    }

    #[tokio::test]
    async fn sse_delivers_published_event_to_connected_client() {
        let (state, token, _db) = test_state_with_subscriber().await;
        let app = create_router(state.clone(), Vec::new());

        // The handler subscribes while building the response; the event is
        // published only after the subscription is in place.
        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/events")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()["content-type"],
            "text/event-stream",
            "SSE content type"
        );

        let mut data = res.into_body().into_data_stream();

        state
            .events
            .publish(&StreamStarted {
                user_id: mariner_core::UserId::new(),
                item_id: mariner_core::ItemId::new(),
                position_seconds: 0.0,
            })
            .await;

        let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), data.next())
            .await
            .expect("timed out waiting for the SSE event")
            .expect("stream ended before the event arrived")
            .expect("SSE body read error");
        let text = String::from_utf8_lossy(&chunk);
        assert!(text.contains("event: stream.started"), "got: {text}");
        assert!(text.contains("\"event\":\"stream.started\""), "got: {text}");
    }

    #[tokio::test]
    async fn sse_lag_emits_error_event_then_ends_stream() {
        // A capacity-1 channel forces a lag: two events published before the
        // client reads means the first is overwritten.
        let db = mariner_core::test_support::test_db().await;
        let user = mariner_core::test_support::seed_user(&db.handle, "admin", true).await;
        let session = mariner_core::test_support::seed_session(&db.handle, &user.id).await;
        let mut state =
            crate::AppState::new(db.pool.clone(), None).with_write_actor_all(&db.handle);
        let (tx, _) = tokio::sync::broadcast::channel(1);
        state.event_broadcast = tx.clone();
        state.events.subscribe(SseSubscriber::new(tx));

        let token = session.token;
        let app = create_router(state.clone(), Vec::new());

        let res = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/events")
                    .header("cookie", format!("mariner_session={token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let mut data = res.into_body().into_data_stream();

        // Both publishes land after the client subscribed; the second one
        // overwrites the first in the capacity-1 buffer.
        let event = || StreamStarted {
            user_id: mariner_core::UserId::new(),
            item_id: mariner_core::ItemId::new(),
            position_seconds: 0.0,
        };
        state.events.publish(&event()).await;
        state.events.publish(&event()).await;

        let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), data.next())
            .await
            .expect("timed out waiting for the lag error")
            .expect("stream ended before the lag error")
            .expect("SSE body read error");
        let text = String::from_utf8_lossy(&chunk);
        assert!(text.contains("event: error"), "got: {text}");
        assert!(text.contains("reconnect"), "got: {text}");

        // The stream must end after the error event.
        let next = tokio::time::timeout(std::time::Duration::from_secs(5), data.next())
            .await
            .expect("timed out waiting for the stream to end");
        assert!(next.is_none(), "stream must close after the lag error");
    }

    /// At the subscriber cap the route refuses with 503 + `Retry-After`
    /// instead of opening another stream, and the permit is released when the
    /// existing stream is dropped (client disconnect).
    #[tokio::test]
    async fn sse_subscriber_cap_returns_503_and_releases_permit() {
        let (mut state, token, _db) = test_state_with_subscriber().await;
        // One slot makes the cap trivial to hit in a test.
        state.sse_subscribers = std::sync::Arc::new(crate::SseLimits::new(1, 1));
        let app = create_router(state, Vec::new());

        let request = || {
            Request::builder()
                .method("GET")
                .uri("/api/v1/events")
                .header("cookie", format!("mariner_session={token}"))
                .body(Body::empty())
                .unwrap()
        };

        let first = app.clone().oneshot(request()).await.unwrap();
        assert_eq!(
            first.status(),
            StatusCode::OK,
            "first subscriber must get the stream"
        );

        let second = app.clone().oneshot(request()).await.unwrap();
        assert_eq!(
            second.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "subscriber over the cap must be refused, not streamed"
        );
        assert_eq!(
            second.headers()["retry-after"].to_str().unwrap(),
            crate::SSE_RETRY_AFTER_SECONDS.to_string(),
            "503 must advertise the retry delay"
        );
        let bytes = http_body_util::BodyExt::collect(second.into_body())
            .await
            .unwrap()
            .to_bytes();
        let body = String::from_utf8_lossy(&bytes);
        assert!(body.contains("service_unavailable"), "got: {body}");
        assert!(body.contains("event streams"), "got: {body}");

        // Dropping the response drops the stream, which releases the permit.
        drop(first);
        let third = app.clone().oneshot(request()).await.unwrap();
        assert_eq!(
            third.status(),
            StatusCode::OK,
            "the permit must be released when the stream ends"
        );
    }
}
