use super::*;
use mariner_core::{Gateway, LibraryType, NewTvShow, TvmazeProvider, test_support};
use serde_json::json;
use std::{sync::Arc, time::Duration};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

// 67 seasons, like https://api.tvmaze.com/shows/4139?embed=seasons.
// The real 20/10s limiter needs four windows for the 72 requests.
async fn long_show() -> MockServer {
    let server = MockServer::start().await;
    let mut seasons = Vec::new();
    let mut episodes = Vec::new();
    for n in 1..=67 {
        seasons.push(json!({"id":n,"number":n,"episodeOrder":1}));
        let ep = json!({"id":n,"season":n,"number":1,"type":"regular","name":"Pilot"});
        Mock::given(path(format!("/seasons/{n}/episodes")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!([ep])))
            .mount(&server)
            .await;
        episodes.push(ep);
    }
    for (suffix, body) in [
        (
            "",
            json!({"id":4139,"name":"Long Show","_embedded":{"seasons":seasons}}),
        ),
        ("/seasons", json!(seasons)),
        ("/episodes", json!(episodes)),
        ("/cast", json!([])),
        ("/images", json!([])),
    ] {
        Mock::given(path(format!("/shows/4139{suffix}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    server
}

#[tokio::test]
async fn paced_show_apply_has_a_separate_bounded_preparation_deadline() {
    let (state, token, db) = crate::test_helpers::authenticated_test_state().await;
    let lib = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
    let now = test_support::now_secs();
    let show = test_support::insert_tv_show(
        &db.handle,
        &NewTvShow {
            library_id: lib.id,
            title: "Previous".into(),
            provider: Some("stub".into()),
            provider_id: Some("stub-tv-full".into()),
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .unwrap();
    let server = long_show().await;
    for exhaust in [true, false] {
        let gateway = Gateway::new().with_match_providers(
            LibraryType::Tv,
            vec![Arc::new(TvmazeProvider::for_test_server(server.uri()))],
        );
        let mut service = EnrichmentService::new(
            db.pool.clone(),
            gateway,
            mariner_core::events::EventBus::new(),
            db.handle.clone(),
        );
        if exhaust {
            service = service.with_per_item_timeout(8);
        }
        let ticket = db.handle.match_ticket(show.id.as_str()).await;
        let app = crate::routes::router().with_state(state.clone().with_enrichment(service));
        let request = app.oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/admin/shows/{}/metadata/apply", show.id))
                .header("cookie", format!("mariner_session={token}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"provider":"tvmaze","provider_id":"4139"}"#))
                .unwrap(),
        );
        tokio::pin!(request);
        let offset = server.received_requests().await.unwrap().len();
        tokio::time::pause();
        let hold_clock = tokio::spawn(async {
            loop {
                tokio::task::yield_now().await;
            }
        });
        let start = tokio::time::Instant::now();
        // Keep virtual time stationary during local HTTP and SQLite I/O.
        // Split each window so even a response still in flight at a tick
        // stays below the test HTTP client's ten-second request timeout.
        let mut next = 10;
        let watchdog = std::time::Instant::now();
        let response = loop {
            assert!(
                watchdog.elapsed() < Duration::from_secs(10),
                "stalled before request {next}"
            );
            tokio::select! {
                biased;
                response=&mut request=>break response.unwrap(),
                ()=tokio::task::yield_now()=>{}
            }
            if next <= 70 && server.received_requests().await.unwrap().len() - offset >= next {
                // Expire the short budget before the second window opens.
                let tick = if exhaust { 4001 } else { 5001 };
                next += 10;
                tokio::time::advance(Duration::from_millis(tick)).await;
            }
        };
        hold_clock.abort();
        let elapsed = start.elapsed();
        tokio::time::resume();
        let calls = server.received_requests().await.unwrap();
        let current = mariner_core::models::tv_show::find_by_id(&db.pool, show.id.clone())
            .await
            .unwrap();
        if exhaust {
            let status = response.status();
            let body = body_json(response).await;
            assert_eq!(
                status,
                StatusCode::SERVICE_UNAVAILABLE,
                "{body} at {elapsed:?} after {} calls",
                calls.len() - offset
            );
            assert_eq!(body["code"], "service_unavailable");
            assert_eq!(elapsed, Duration::from_millis(8002));
            assert_eq!(calls.len() - offset, 20);
            assert_eq!(db.handle.queued_low_writes(), 0);
            assert_eq!(current.provider_id, show.provider_id);
            assert_eq!(current.provider, show.provider);
            assert!(ticket.commit().await.is_ok());
        } else {
            assert_eq!(response.status(), StatusCode::OK);
            assert!(elapsed > crate::routes::NON_STREAMING_REQUEST_TIMEOUT);
            assert_eq!(calls.len() - offset, 72);
            for n in 1..=67 {
                assert_eq!(
                    calls[offset + 2 + n].url.path(),
                    format!("/seasons/{n}/episodes")
                );
            }
            assert_eq!(current.provider_id.as_deref(), Some("4139"));
            assert!(ticket.commit().await.is_err());
        }
    }
}
