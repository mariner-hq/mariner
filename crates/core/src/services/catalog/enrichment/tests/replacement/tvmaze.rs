//! Public Office inventories observed 2026-12-27. Retain the identifiers and
//! coordinates, not provider text. No external requests in these tests.
use super::*;
use serde_json::json;
use wiremock::{
    Mock, MockServer, ResponseTemplate,
    matchers::{path, query_param},
};

// https://api.tvmaze.com/shows/526/seasons and /shows/526/episodes?specials=1
// https://api.tvmaze.com/shows/1292/seasons and /shows/1292/episodes?specials=1
#[derive(Clone, Copy, PartialEq)]
enum Inventory {
    Complete,
    Conflict,
    Truncated,
    MissingSeason,
    Unavailable,
}

async fn office_server(us: bool, scenario: Inventory) -> MockServer {
    let server = MockServer::start().await;
    let (id, first_season, mut episode, counts, orders) = if us {
        (
            526,
            2087,
            47640,
            vec![6, 22, 25, 19, 28, 26, 27, 24, 25],
            vec![6, 22, 25, 19, 28, 26, 26, 24, 27],
        )
    } else {
        (1292, 5176, 110273, vec![6, 6], vec![6, 6])
    };
    let mut seasons = Vec::new();
    let mut episodes = Vec::new();
    for (index, (count, order)) in counts.into_iter().zip(orders).enumerate() {
        let season = index + 1;
        let season_id = first_season + index;
        seasons.push(json!({"id":season_id,"number":season,"episodeOrder":order}));
        let mut rows = Vec::new();
        for number in 1..=count {
            let key = match (season, number) {
                (7, 23) => 2326095,
                (9, 24) => 711197,
                (9, 25) => 711203,
                _ => {
                    episode += 1;
                    episode - 1
                }
            };
            rows.push(json!({"id":key,"season":season,"number":number,"type":"regular","name":format!("Episode {key}")}));
        }
        if season == 9 {
            rows.push(json!({"id":47839,"season":9,"number":null,"type":"insignificant_special"}));
        } else if !us && season == 2 {
            for key in [110285, 110286] {
                rows.push(json!({"id":key,"season":2,"number":null,"type":"significant_special"}));
            }
        }
        episodes.extend_from_slice(&rows);
        // https://api.tvmaze.com/seasons/2093/episodes and /seasons/2095/episodes
        if scenario == Inventory::Conflict && season == 9 {
            // Same length and IDs; two coordinates contradict the show response.
            rows[0]["number"] = json!(2);
            rows[1]["number"] = json!(1);
        }
        let response = if scenario == Inventory::Unavailable && season == 7 {
            ResponseTemplate::new(503)
        } else {
            ResponseTemplate::new(200).set_body_json(rows)
        };
        Mock::given(path(format!("/seasons/{season_id}/episodes")))
            .respond_with(response)
            .expect(match scenario {
                Inventory::MissingSeason => 0,
                Inventory::Truncated | Inventory::Unavailable if season > 7 => 0,
                _ => 1,
            })
            .mount(&server)
            .await;
    }
    assert_eq!(episodes.len(), if us { 203 } else { 14 });
    let embedded = json!({"seasons":seasons});
    if scenario == Inventory::Truncated {
        episodes.retain(|ep| ep["id"] != 47791);
    } else if scenario == Inventory::MissingSeason {
        seasons.retain(|s| s["number"] != 7);
        episodes.retain(|ep| ep["season"] != 7);
    }
    for (suffix, body) in [
        ("/seasons", json!(seasons)),
        ("/cast", json!([])),
        ("/images", json!([])),
    ] {
        Mock::given(path(format!("/shows/{id}{suffix}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(body))
            .mount(&server)
            .await;
    }
    Mock::given(path(format!("/shows/{id}")))
        .and(query_param("embed", "seasons"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(json!({"id":id,"name":"The Office","_embedded":embedded})),
        )
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(path(format!("/shows/{id}/episodes")))
        .and(query_param("specials", "1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(episodes))
        .expect(1)
        .mount(&server)
        .await;
    server
}

#[tokio::test]
async fn office_reconciles_both_disputed_orders_and_preserves_owned_files() {
    let db = test_support::test_db().await;
    let (h, p) = (&db.handle, &db.pool);
    let lib = test_support::seed_library(h, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(h, &lib.id, "The Office", None).await;
    let mut files = Vec::new();
    for (s, n) in [(1, 1), (2, 2), (7, 27), (9, 25)] {
        let season = test_support::seed_tv_season(h, &show.id, s).await;
        files.push(
            insert_episode_item(
                h,
                &lib.id,
                &season.id,
                n,
                &format!("/tv/Office.S{s:02}E{n:02}.mkv"),
            )
            .await,
        );
    }
    test_support::seed_media_metadata_with(
        h,
        &files[1],
        "Local",
        test_support::SeedMediaMetadata {
            provider: Some("nfo".into()),
            ..Default::default()
        },
    )
    .await;
    let service = |server: &MockServer| {
        EnrichmentService::new(
            p.clone(),
            Gateway::new().with_match_providers(
                LibraryType::Tv,
                vec![Arc::new(
                    mariner_providers::TvmazeProvider::for_test_server(server.uri()),
                )],
            ),
            EventBus::new(),
            h.clone(),
        )
    };
    let uk = office_server(false, Inventory::Complete).await;
    service(&uk)
        .apply_provider_metadata_for_show(show.id.clone(), "tvmaze", "1292")
        .await
        .unwrap();
    test_support::seed_metadata_override(h, &files[0], "title", "Personal").await;
    let old = media_metadata::find_by_media_item_id(p, files[0].clone())
        .await
        .unwrap();
    assert_eq!(old.provider_id.as_deref(), Some("110273"));
    let inconsistent = office_server(true, Inventory::Conflict).await;
    let err = service(&inconsistent)
        .apply_provider_metadata_for_show(show.id.clone(), "tvmaze", "526")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("contradictory TVmaze"), "{err}");
    assert_eq!(
        media_metadata::find_by_media_item_id(p, files[0].clone())
            .await
            .unwrap(),
        old
    );
    assert_eq!(
        tv_show::find_by_id(p, show.id.clone())
            .await
            .unwrap()
            .provider_id
            .as_deref(),
        Some("1292")
    );
    let us = office_server(true, Inventory::Complete).await;
    let result = service(&us)
        .apply_provider_metadata_for_show(show.id.clone(), "tvmaze", "526")
        .await
        .unwrap();
    assert_eq!(result.episodes_written, 3);
    for (index, key) in [(0, "47640"), (2, "47791"), (3, "711203")] {
        assert_eq!(
            media_metadata::find_by_media_item_id(p, files[index].clone())
                .await
                .unwrap()
                .provider_id
                .as_deref(),
            Some(key)
        );
    }
    assert_eq!(
        media_metadata::find_by_media_item_id(p, files[1].clone())
            .await
            .unwrap()
            .title,
        "Local"
    );
    assert_eq!(
        models::metadata_override::find_by_media_item_id_and_field(p, files[0].clone(), "title")
            .await
            .unwrap()
            .override_value,
        "Personal"
    );

    let before = media_metadata::find_by_media_item_id(p, files[2].clone())
        .await
        .unwrap();
    let registry = || episode_keys(p, &files[2]);
    let keys = registry().await;
    assert!(!keys.is_empty());
    for scenario in [
        Inventory::Truncated,
        Inventory::MissingSeason,
        Inventory::Unavailable,
    ] {
        let incomplete = office_server(true, scenario).await;
        let generation = h.match_ticket(show.id.as_str()).await;
        let outcome = service(&incomplete)
            .apply_provider_metadata_for_show(show.id.clone(), "tvmaze", "526")
            .await;
        let after = media_metadata::find_by_media_item_id(p, files[2].clone())
            .await
            .unwrap();
        assert!(
            outcome.is_err(),
            "truncated Office accepted: {outcome:?}, S7E27 {:?} -> {:?}",
            before.provider_id,
            after.provider_id
        );
        let err = outcome.unwrap_err().to_string();
        let expected = match scenario {
            Inventory::Unavailable => "503",
            Inventory::MissingSeason => "contradictory TVmaze season index",
            _ => "contradictory TVmaze season inventory",
        };
        assert!(err.contains(expected), "{err}");
        assert_eq!(after, before);
        assert_eq!(registry().await, keys);
        assert!(generation.commit().await.is_ok());
    }
    // Both indexes and the full list agree that UK has no season 7.
    // A verified absence must still clear stale provider metadata.
    let verified = office_server(false, Inventory::Complete).await;
    service(&verified)
        .apply_provider_metadata_for_show(show.id.clone(), "tvmaze", "1292")
        .await
        .unwrap();
    let cleared = media_metadata::find_by_media_item_id(p, files[2].clone())
        .await
        .unwrap();
    assert!(cleared.provider_id.is_none() && cleared.needs_review);
    assert!(registry().await.is_empty());
    let restored = office_server(true, Inventory::Complete).await;
    service(&restored)
        .apply_provider_metadata_for_show(show.id.clone(), "tvmaze", "526")
        .await
        .unwrap();
    assert_eq!(
        media_metadata::find_by_media_item_id(p, files[1].clone())
            .await
            .unwrap()
            .title,
        "Local"
    );
    assert_eq!(
        models::metadata_override::find_by_media_item_id_and_field(p, files[0].clone(), "title")
            .await
            .unwrap()
            .override_value,
        "Personal"
    );
    let specials = test_support::seed_tv_season(h, &show.id, 0).await;
    let special = insert_episode_item(h, &lib.id, &specials.id, 1, "/tv/Office.S00E01.mkv").await;
    test_support::seed_media_metadata(h, &special, "Local special").await;
    let retry = office_server(false, Inventory::Complete).await;
    let err = service(&retry)
        .apply_provider_metadata_for_show(show.id.clone(), "tvmaze", "1292")
        .await
        .unwrap_err();
    assert!(err.to_string().contains("unnumbered specials"), "{err}");
    assert_eq!(
        tv_show::find_by_id(p, show.id)
            .await
            .unwrap()
            .provider_id
            .as_deref(),
        Some("526")
    );
    assert_eq!(
        media_metadata::find_by_media_item_id(p, special)
            .await
            .unwrap()
            .title,
        "Local special"
    );
}
