//! Server-sent events endpoint (MAR-048).
//!
//! `GET /api/v1/events` streams every published domain event to connected
//! clients via a shared `tokio::sync::broadcast` channel. The [`SseSubscriber`]
//! (registered on the EventBus in the binary crate) pushes serialized events
//! onto the channel; this endpoint fans them out to one receiver per client.
//! The stream is live-only — history lives in the activity-feed endpoint.

use crate::error::ApiError;
use crate::error::ErrorBody;
use crate::middleware::auth::AuthUser;
use axum::extract::State;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::Router;
use std::convert::Infallible;
use tokio::sync::broadcast::error::RecvError;

pub fn router() -> Router<crate::AppState> {
    Router::new().route("/api/v1/events", axum::routing::get(events))
}

/// Stream every domain event as a server-sent event (MAR-048).
///
/// Each SSE message carries the event name in the `event:` field and the
/// serialized event (including its `event` field) in `data:`. A client that
/// falls behind the broadcast buffer receives one `error` event and the
/// stream closes — reconnect to resume.
#[utoipa::path(
    get,
    path = "/api/v1/events",
    tag = "events",
    responses(
        (status = 200, description = "Server-sent event stream", content_type = "text/event-stream"),
        (status = 401, description = "Unauthorized", body = ErrorBody),
    )
)]
pub async fn events(
    _auth: AuthUser,
    State(tx): State<tokio::sync::broadcast::Sender<String>>,
) -> Result<Sse<impl futures::Stream<Item = Result<SseEvent, Infallible>>>, ApiError> {
    let stream =
        futures::stream::unfold(StreamState::Receiving(tx.subscribe()), |state| async move {
            let StreamState::Receiving(mut rx) = state else {
                return None;
            };
            match rx.recv().await {
                Ok(json) => {
                    let name = event_name_from_json(&json);
                    let event = SseEvent::default().data(json).event(name);
                    Some((Ok::<_, Infallible>(event), StreamState::Receiving(rx)))
                }
                Err(RecvError::Lagged(skipped)) => {
                    // The client fell behind the bounded buffer. End the
                    // stream with an explicit error event so it reconnects
                    // with a fresh receiver instead of showing a silent gap.
                    let event = SseEvent::default()
                        .event("error")
                        .data(format!("lagged behind by {skipped} events; reconnect"));
                    Some((Ok::<_, Infallible>(event), StreamState::Ended))
                }
                Err(RecvError::Closed) => None,
            }
        });

    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}

/// Unfold state: receiving from the channel, or ended after a lag error.
enum StreamState {
    Receiving(tokio::sync::broadcast::Receiver<String>),
    Ended,
}

/// Extract the event name embedded in the serialized JSON for the SSE
/// `event:` field. Unknown shapes fall back to the generic `message` name.
fn event_name_from_json(json: &str) -> String {
    serde_json::from_str::<serde_json::Value>(json)
        .ok()
        .and_then(|v| v.get("event").and_then(|e| e.as_str()).map(str::to_owned))
        .unwrap_or_else(|| "message".to_owned())
}

// ── Tests ──────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use crate::create_router;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use futures::StreamExt;
    use mariner_core::event_subscribers::SseSubscriber;
    use mariner_core::events::StreamStarted;
    use tower::util::ServiceExt;

    async fn test_state_with_subscriber() -> (crate::AppState, String) {
        let pool = mariner_core::test_support::test_pool().await;
        let mut state = crate::AppState::new(pool, None);
        // Mirror the binary crate's wiring: the SSE subscriber pushes onto
        // the channel the route reads from.
        let (tx, _) =
            tokio::sync::broadcast::channel(mariner_core::event_subscribers::SSE_CHANNEL_CAPACITY);
        state.event_broadcast = tx.clone();
        state.events.subscribe(SseSubscriber::new(tx));

        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");

        (state, token)
    }

    #[tokio::test]
    async fn unauthenticated_events_request_is_rejected() {
        let (state, _token) = test_state_with_subscriber().await;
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

    #[tokio::test]
    async fn sse_delivers_published_event_to_connected_client() {
        let (state, token) = test_state_with_subscriber().await;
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
        let pool = mariner_core::test_support::test_pool().await;
        let mut state = crate::AppState::new(pool, None);
        let (tx, _) = tokio::sync::broadcast::channel(1);
        state.event_broadcast = tx.clone();
        state.events.subscribe(SseSubscriber::new(tx));

        let user = state
            .user_service
            .register_first_admin("admin", "password", None)
            .await
            .expect("register admin");
        let token = state
            .auth_service
            .create_session(user.id)
            .await
            .expect("create session");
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
}
