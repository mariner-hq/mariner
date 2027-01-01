use super::*;
use crate::events::{DomainEvent, EventSubscriber};
use crate::test_support;
use mariner_db::models::media_item;
use mariner_db::models::{self, genre, person};
use mariner_db::models::{PipelineStatus, library};
use mariner_providers::gateway::Gateway;
use mariner_providers::{
    MatchProvider, ProviderCastMember, ProviderCrewMember, ProviderMediaType, ProviderMetadata,
    ProviderSearchResult, ProviderSeason, RateLimit, StubProvider,
};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;
use tempfile::TempDir;

/// Create a library, insert a media item, and return both.
async fn setup_library_with_item(
    handle: &WriteActorHandle,
    lib_type: LibraryType,
    dir: &TempDir,
    filename: &str,
) -> (models::Library, MediaItem) {
    let lib =
        test_support::seed_library(handle, &format!("test-{}", lib_type.as_str()), lib_type, "")
            .await;
    let t = lib.created_at;

    let file_path = dir.path().join(filename);
    std::fs::write(&file_path, b"test content").expect("write test file");
    let meta = std::fs::metadata(&file_path).expect("metadata");

    let item = media_item::insert(
        handle,
        &models::NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path(file_path.to_string_lossy().to_string())
            .size(meta.len() as i64)
            .mtime(
                meta.modified()
                    .unwrap()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs() as i64,
            )
            .season_id(None)
            .episode_number(None)
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .unwrap(),
    )
    .await
    .expect("insert media item");

    (lib, item)
}

fn stub_provider() -> Arc<dyn MatchProvider> {
    Arc::new(StubProvider::new())
}

async fn enrichment_service(pool: SqlitePool, write_actor: WriteActorHandle) -> EnrichmentService {
    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![stub_provider()])
        .with_match_providers(LibraryType::Tv, vec![stub_provider(), stub_provider()])
        .with_match_providers(LibraryType::Music, vec![stub_provider()]);
    EnrichmentService::new_for_test(pool, gateway, EventBus::new(), write_actor).await
}

/// A provider that never matches, standing in for a provider the admin removed
/// or disabled. The gateway reports exhausted after the walk.
struct UnmatchedProvider;

#[async_trait::async_trait]
impl MatchProvider for UnmatchedProvider {
    fn name(&self) -> &'static str {
        "unmatched"
    }
    async fn search(
        &self,
        query: &str,
        _media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        Err(ProviderError::NotFound(query.to_owned()))
    }
    async fn fetch_details(&self, _provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        unreachable!()
    }
}

/// A movie service whose only match provider never matches.
async fn unmatched_movie_service(
    pool: SqlitePool,
    write_actor: WriteActorHandle,
) -> EnrichmentService {
    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![Arc::new(UnmatchedProvider)])
        .with_match_providers(LibraryType::Tv, vec![stub_provider(), stub_provider()])
        .with_match_providers(LibraryType::Music, vec![stub_provider()]);
    EnrichmentService::new_for_test(pool, gateway, EventBus::new(), write_actor).await
}

#[tokio::test]
async fn enrich_item_with_nfo_skips_provider() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, _item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;

    let nfo_path = mariner_providers::nfo_path_for(&dir.path().join("Example Title (2010).mkv"));
    let nfo_xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<movie>
    <title>Example Title</title>
    <year>2010</year>
    <runtime>148</runtime>
    <plot>A dream within a dream.</plot>
    <mpaa>PG-13</mpaa>
</movie>"#;
    std::fs::write(&nfo_path, nfo_xml).expect("write nfo");

    // Panics if reached — proves the NFO path never calls the provider.
    struct PanicProvider;
    #[async_trait::async_trait]
    impl MatchProvider for PanicProvider {
        fn name(&self) -> &'static str {
            "panic"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            panic!("provider.search should not be called when NFO exists");
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            panic!("provider.fetch_details should not be called when NFO exists");
        }
    }

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![Arc::new(PanicProvider)])
        .with_match_providers(
            LibraryType::Tv,
            vec![Arc::new(PanicProvider), Arc::new(PanicProvider)],
        )
        .with_match_providers(LibraryType::Music, vec![Arc::new(PanicProvider)]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;

    let item = media_item::find_by_id(&pool, _item.id)
        .await
        .expect("find item");
    let result = service.enrich_item(item.id.clone(), None).await;
    assert!(
        result.is_ok(),
        "enrichment should succeed via NFO: {:?}",
        result.err()
    );

    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("metadata should exist");
    assert_eq!(meta.title, "Example Title");
    assert_eq!(meta.year, Some(2010));
}

#[tokio::test]
async fn ambiguous_match_stores_nothing_and_flags_for_review() {
    // An ambiguous match stores NO provider metadata: the item gets a fallback
    // title row flagged needs_review, which the health page surfaces for resolve.
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    // "Example Title" matches two stub results and has no year, so it stays ambiguous.
    let (_lib, item) =
        setup_library_with_item(&handle, LibraryType::Movie, &dir, "Example Title.mkv").await;

    let service = enrichment_service(pool.clone(), handle.clone()).await;
    let err = service
        .enrich_item(item.id.clone(), None)
        .await
        .expect_err("ambiguous match must fail enrichment");
    assert!(
        matches!(err, EnrichmentError::Gateway(GatewayError::Ambiguous)),
        "expected Gateway(Ambiguous), got {err:?}"
    );

    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("fallback row should exist");
    assert_eq!(meta.provider.as_deref(), Some("fallback"));
    assert!(
        meta.needs_review,
        "ambiguous match must be flagged for admin review"
    );
}

#[tokio::test]
async fn successful_match_populates_all_related_tables() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Full Test Movie (2020).mkv",
    )
    .await;

    let service = enrichment_service(pool.clone(), handle.clone()).await;
    service
        .enrich_item(item.id.clone(), None)
        .await
        .expect("enrichment should succeed");

    let meta = media_metadata::find_by_media_item_id(&pool, item.id.clone())
        .await
        .expect("metadata should exist");
    assert_eq!(meta.title, "Full Test Movie");
    assert_eq!(meta.year, Some(2020));

    let genres = genre::find_genres_for_item(&pool, item.id.clone())
        .await
        .expect("find genres");
    assert!(!genres.is_empty(), "should have genres");
    let genre_names: Vec<&str> = genres.iter().map(|g| g.name.as_str()).collect();
    assert!(genre_names.contains(&"Action"));
    assert!(genre_names.contains(&"Adventure"));

    let cast = person::find_cast_for_item(&pool, item.id.clone())
        .await
        .expect("find cast");
    assert!(!cast.is_empty(), "should have cast");

    let crew = person::find_crew_for_item(&pool, item.id)
        .await
        .expect("find crew");
    assert!(!crew.is_empty(), "should have crew");
}

#[tokio::test]
async fn enrich_item_full_persists_movie_no_waste_fields() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "No Waste Movie (2022).mkv",
    )
    .await;

    // A needs_review row: `enrich_item_full` must overwrite it and clear the flag.
    let t = test_support::now_secs();
    test_support::insert_media_metadata(
        &handle,
        &media_metadata::NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title("Old Flagged Title".to_owned())
            .provider(Some("stub".to_owned()))
            .needs_review(true)
            .created_at(t)
            .updated_at(t)
            .build()
            .unwrap(),
    )
    .await
    .expect("pre-seed needs-review metadata");

    // The full no-waste surface: extended columns, remote ids, cast, and a trailer.
    let movie = mariner_providers::ProviderMetadata {
        provider_id: "stub-movie-nowaste".into(),
        title: "No Waste Movie".into(),
        year: Some(2022),
        media_type: ProviderMediaType::Movie,
        runtime: Some(110),
        overview: Some("A film that wastes nothing.".into()),
        poster_url: Some("https://example.com/poster.jpg".into()),
        provider: "stub".into(),
        release_date: Some("2022-06-10".into()),
        vote_average: Some(7.5),
        vote_count: Some(42),
        content_rating: Some("PG-13".into()),
        remote_ids: vec![mariner_providers::ProviderRemoteId {
            source: "imdb".into(),
            id: "tt9999999".into(),
        }],
        status: Some("Released".into()),
        tagline: Some("Leave nothing behind.".into()),
        genres: vec![mariner_providers::ProviderGenre {
            provider_id: Some("28".into()),
            name: "Action".into(),
            remote_ids: vec![],
            canonical_key: None,
        }],
        cast: vec![mariner_providers::ProviderCastMember {
            provider_id: Some("42".into()),
            name: "Al Pacino".into(),
            character: Some("The Lead".into()),
            order: Some(0),
            image_url: None,
            remote_ids: vec![],

            translations: vec![],
        }],
        crew: vec![],
        companies: vec![mariner_providers::ProviderCompany {
            name: "Legendary Pictures".into(),
            provider_id: Some("c-7".into()),
            slug: Some("legendary".into()),
        }],
        trailers: vec![mariner_providers::ProviderTrailer {
            name: Some("Trailer".into()),
            url: Some("https://www.youtube.com/watch?v=abc".into()),
            kind: Some("Trailer".into()),
            is_official: Some(true),
            provider_id: Some("vid-1".into()),
            ..Default::default()
        }],
        ..Default::default()
    };

    let stub: Arc<dyn MatchProvider> = Arc::new(StubProvider::with_custom_data(vec![movie]));
    let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![stub]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;

    let result = service
        .enrich_item_full(item.id.clone())
        .await
        .expect("enrich_item_full should succeed");
    assert_eq!(result.items_written, 1);

    // Queried directly — the core `MediaMetadata` model doesn't carry `status` yet.
    let meta = media_metadata::find_by_media_item_id(&pool, item.id.clone())
        .await
        .expect("metadata row");
    assert_eq!(meta.title, "No Waste Movie");
    assert!(
        !meta.needs_review,
        "re-enrichment must clear the needs-review flag"
    );
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM media_metadata WHERE media_item_id = ?1")
            .bind(item.id.clone())
            .fetch_one(&pool)
            .await
            .expect("status column");
    assert_eq!(status.as_deref(), Some("Released"));

    // The stub's 7.5/10 rating normalizes to 75 on the 0..100 mariner axis.
    let scores = mariner_db::models::provider_score::find_for_entity(
        &pool,
        mariner_db::models::provider_score::ScoreEntity::Movie,
        &item.id.to_string(),
    )
    .await
    .expect("provider scores");
    assert_eq!(scores.len(), 1);
    assert_eq!(scores[0].provider, "stub");
    assert_eq!(scores[0].normalized, 75.0);
    let mariner: Option<f64> =
        sqlx::query_scalar("SELECT mariner_score FROM media_metadata WHERE media_item_id = ?1")
            .bind(item.id.clone())
            .fetch_one(&pool)
            .await
            .expect("mariner column");
    assert_eq!(mariner, Some(75.0));

    let ids = mariner_db::models::provider_id::find_ids_for_entity(
        &pool,
        mariner_db::models::provider_id::ProviderIdEntity::Movie,
        &item.id.to_string(),
    )
    .await
    .expect("provider ids");
    assert!(
        ids.iter()
            .any(|r| r.provider == "stub" && r.provider_key == "stub-movie-nowaste"),
        "canonical provider id recorded"
    );
    assert!(
        ids.iter().any(|r| r.provider == "imdb"),
        "imdb remote id recorded"
    );

    let trailers: Vec<(String,)> =
        sqlx::query_as("SELECT url FROM media_item_trailers WHERE media_item_id = ?1")
            .bind(item.id.clone())
            .fetch_all(&pool)
            .await
            .expect("trailers");
    assert_eq!(trailers.len(), 1);
    assert_eq!(trailers[0].0, "https://www.youtube.com/watch?v=abc");

    let genres = genre::find_genres_for_item(&pool, item.id.clone())
        .await
        .expect("genres");
    assert!(!genres.is_empty());

    let companies = mariner_db::models::company::find_companies_for_item(&pool, item.id.clone())
        .await
        .expect("companies");
    assert_eq!(companies.len(), 1);
    assert_eq!(companies[0].name, "Legendary Pictures");
    assert_eq!(companies[0].provider_id.as_deref(), Some("c-7"));
    let company_ids = mariner_db::models::provider_id::find_ids_for_entity(
        &pool,
        mariner_db::models::provider_id::ProviderIdEntity::Company,
        &companies[0].id.to_string(),
    )
    .await
    .expect("company provider ids");
    assert!(
        company_ids
            .iter()
            .any(|r| r.provider == "stub" && r.provider_key == "c-7"),
        "company provider id recorded"
    );

    let cast = person::find_cast_for_item(&pool, item.id)
        .await
        .expect("cast");
    assert!(!cast.is_empty());
}

#[tokio::test]
async fn cast_and_crew_persist_headshot_and_billing_order() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) =
        setup_library_with_item(&handle, LibraryType::Movie, &dir, "Cast Crew (2020).mkv").await;

    struct CastCrewProvider;
    #[async_trait::async_trait]
    impl MatchProvider for CastCrewProvider {
        fn name(&self) -> &'static str {
            "cast-crew"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![ProviderSearchResult {
                provider_id: "cast-crew-1".into(),
                title: "Cast Crew".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            }])
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Ok(ProviderMetadata {
                provider_id: "cast-crew-1".into(),
                title: "Cast Crew".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                runtime: None,
                overview: None,
                poster_url: None,
                provider: "cast-crew".into(),
                release_date: None,
                vote_average: None,
                vote_count: None,
                content_rating: None,
                genres: vec![],
                cast: vec![ProviderCastMember {
                    provider_id: Some("actor-1".into()),
                    name: "Actor One".into(),
                    character: Some("Hero".into()),
                    order: Some(3),
                    image_url: Some("https://img.example/actor.jpg".into()),
                    remote_ids: vec![],

                    translations: vec![],
                }],
                crew: vec![ProviderCrewMember {
                    provider_id: Some("director-1".into()),
                    name: "Director One".into(),
                    job: "Director".into(),
                    image_url: Some("https://img.example/director.jpg".into()),
                    remote_ids: vec![],

                    translations: vec![],
                }],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
            })
        }
    }

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![Arc::new(CastCrewProvider)])
        .with_match_providers(LibraryType::Tv, vec![Arc::new(CastCrewProvider)])
        .with_match_providers(LibraryType::Music, vec![Arc::new(CastCrewProvider)]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;

    service
        .enrich_item(item.id.clone(), None)
        .await
        .expect("enrichment should succeed");

    let cast = person::find_cast_for_item(&pool, item.id.clone())
        .await
        .expect("find cast");
    assert_eq!(cast.len(), 1, "one cast member persisted");
    assert_eq!(
        cast[0].headshot_url.as_deref(),
        Some("https://img.example/actor.jpg"),
        "cast headshot_url must round-trip"
    );
    assert_eq!(
        cast[0].billing_order,
        Some(3),
        "cast billing_order must round-trip the provider's order"
    );

    let crew = person::find_crew_for_item(&pool, item.id.clone())
        .await
        .expect("find crew");
    assert_eq!(crew.len(), 1, "one crew member persisted");
    assert_eq!(
        crew[0].headshot_url.as_deref(),
        Some("https://img.example/director.jpg"),
        "crew headshot_url must round-trip"
    );

    // Every headshotted member gets a `people_images` row for the headshot route.
    let headshot_rows: Vec<(String, String)> =
        sqlx::query_as("SELECT kind, url FROM people_images ORDER BY url")
            .fetch_all(&pool)
            .await
            .expect("people_images rows");
    assert_eq!(
        headshot_rows,
        vec![
            (
                "headshot".to_owned(),
                "https://img.example/actor.jpg".to_owned()
            ),
            (
                "headshot".to_owned(),
                "https://img.example/director.jpg".to_owned()
            ),
        ],
        "cast + crew headshots must both land as people_images rows"
    );

    // Re-enrichment reconciles by provider id and must not duplicate rows.
    service
        .enrich_item(item.id.clone(), None)
        .await
        .expect("re-enrich");
    let again: Vec<(String, String)> =
        sqlx::query_as("SELECT kind, url FROM people_images ORDER BY url")
            .fetch_all(&pool)
            .await
            .expect("people_images rows after re-enrich");
    assert_eq!(
        again, headshot_rows,
        "re-enrichment must not duplicate headshot rows"
    );

    // A person missing a headshot is healed on re-enrichment: the fast-path
    // column and the people_images row are both restored.
    let person_id = cast[0].person_id.clone();
    handle
        .update(
            WritePriority::Low,
            TableName::People,
            vec!["headshot_url", "updated_at"],
            vec![
                SqlValue::null(),
                SqlValue::integer(test_support::now_secs()),
            ],
            vec!["id"],
            vec![SqlValue::text(person_id.to_string())],
        )
        .await
        .expect("clear person headshot column");
    handle
        .delete(
            WritePriority::Low,
            TableName::PeopleImages,
            vec!["person_id"],
            vec![SqlValue::text(person_id.to_string())],
        )
        .await
        .expect("clear person headshot row");
    service
        .enrich_item(item.id.clone(), None)
        .await
        .expect("re-enrich after heal");
    let healed = person::find_by_id(&pool, person_id.clone())
        .await
        .expect("find person");
    assert_eq!(
        healed.headshot_url.as_deref(),
        Some("https://img.example/actor.jpg"),
        "re-enrichment must restore the headshot fast-path column"
    );
    let healed_rows: Vec<(String, String)> =
        sqlx::query_as("SELECT kind, url FROM people_images WHERE person_id = ?1 ORDER BY url")
            .bind(person_id.as_str())
            .fetch_all(&pool)
            .await
            .expect("healed headshot rows");
    assert_eq!(
        healed_rows,
        vec![(
            "headshot".to_owned(),
            "https://img.example/actor.jpg".to_owned()
        )],
        "re-enrichment must restore the people_images row"
    );
}

/// Single-movie provider carrying the given person/genre ids and person remotes.
struct ScriptedProvider {
    title: &'static str,
    provider: &'static str,
    movie_key: &'static str,
    person_key: &'static str,
    person_name: &'static str,
    person_remotes: Vec<mariner_providers::ProviderRemoteId>,
}
#[async_trait::async_trait]
impl MatchProvider for ScriptedProvider {
    fn name(&self) -> &'static str {
        self.provider
    }
    async fn search(
        &self,
        _query: &str,
        _media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        Ok(vec![ProviderSearchResult {
            provider_id: self.movie_key.into(),
            title: self.title.into(),
            year: Some(2021),
            media_type: if self.movie_key.contains("-tv-") {
                ProviderMediaType::Tv
            } else {
                ProviderMediaType::Movie
            },
            poster_url: None,
        }])
    }
    async fn fetch_details(&self, _provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        Ok(ProviderMetadata {
            provider_id: self.movie_key.into(),
            title: self.title.into(),
            year: Some(2021),
            media_type: if self.movie_key.contains("-tv-") {
                ProviderMediaType::Tv
            } else {
                ProviderMediaType::Movie
            },
            provider: self.provider.into(),
            cast: vec![ProviderCastMember {
                provider_id: Some(self.person_key.into()),
                name: self.person_name.into(),
                character: Some("Lead".into()),
                order: Some(0),
                image_url: None,
                remote_ids: self.person_remotes.clone(),

                translations: vec![],
            }],
            genres: vec![mariner_providers::ProviderGenre {
                provider_id: Some("g".into()),
                name: "Drama".into(),
                remote_ids: vec![],
                canonical_key: None,
            }],
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn reconcile_people_by_shared_imdb_id_collapses_across_providers() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (lib, item_a) =
        setup_library_with_item(&handle, LibraryType::Movie, &dir, "Movie A (2021).mkv").await;
    // A second movie in the same library, enriched by a different provider with a
    // different spelling and person id, but the same imdb id.
    let item_b = {
        let t = test_support::now_secs();
        let path_str = dir.path().join("Movie B (2022).mkv");
        std::fs::write(&path_str, b"test content").expect("write");
        let meta = std::fs::metadata(&path_str).expect("meta");
        media_item::insert(
            &handle,
            &models::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(path_str.to_string_lossy().to_string())
                .size(meta.len() as i64)
                .mtime(
                    meta.modified()
                        .unwrap()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64,
                )
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("insert item B")
        .id
    };

    let prov_a = Arc::new(ScriptedProvider {
        title: "Movie A",
        provider: "provA",
        movie_key: "movie-a",
        person_key: "pa-123",
        person_name: "Al Pacino",
        person_remotes: vec![mariner_providers::ProviderRemoteId {
            source: "imdb".into(),
            id: "tt11111".into(),
        }],
    }) as Arc<dyn MatchProvider>;
    let prov_b = Arc::new(ScriptedProvider {
        title: "Movie B",
        provider: "provB",
        movie_key: "movie-b",
        person_key: "pb-456",
        person_name: "Al Pacino Jr.",
        person_remotes: vec![mariner_providers::ProviderRemoteId {
            source: "imdb".into(),
            id: "tt11111".into(),
        }],
    }) as Arc<dyn MatchProvider>;

    // Two single-provider gateways force A through provA and B through provB.
    let gateway_a = Gateway::new().with_match_providers(LibraryType::Movie, vec![prov_a.clone()]);
    let service_a =
        EnrichmentService::new_for_test(pool.clone(), gateway_a, EventBus::new(), handle.clone())
            .await;
    service_a
        .enrich_item(item_a.id.clone(), None)
        .await
        .expect("enrich A via provA");

    let gateway_b = Gateway::new().with_match_providers(LibraryType::Movie, vec![prov_b]);
    let service_b =
        EnrichmentService::new_for_test(pool.clone(), gateway_b, EventBus::new(), handle.clone())
            .await;
    service_b
        .enrich_item(item_b.clone(), None)
        .await
        .expect("enrich B via provB");

    // Both credits must land on ONE person row, reconciled by the shared imdb id.
    let cast_a = person::find_cast_for_item(&pool, item_a.id.clone())
        .await
        .expect("cast A");
    let cast_b = person::find_cast_for_item(&pool, item_b.clone())
        .await
        .expect("cast B");
    assert_eq!(cast_a.len(), 1);
    assert_eq!(cast_b.len(), 1);
    assert_eq!(
        cast_a[0].person_id, cast_b[0].person_id,
        "cross-provider IMDb id must collapse the two spellings to one person"
    );

    // The registry holds BOTH providers' person ids for the same row.
    let pa = mariner_db::models::provider_id::find_entity_ids_by_key(
        &pool,
        mariner_db::models::provider_id::ProviderIdEntity::Person,
        "provA",
        "pa-123",
    )
    .await
    .expect("pa row");
    let pb = mariner_db::models::provider_id::find_entity_ids_by_key(
        &pool,
        mariner_db::models::provider_id::ProviderIdEntity::Person,
        "provB",
        "pb-456",
    )
    .await
    .expect("pb row");
    assert_eq!(pa, vec![cast_a[0].person_id.to_string()]);
    assert_eq!(pb, vec![cast_b[0].person_id.to_string()]);
}

#[tokio::test]
async fn already_enriched_item_is_skipped() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;

    test_support::upsert_media_metadata(
        &db.handle,
        &db.pool,
        UpsertMetadata {
            media_item_id: item.id,
            metadata: &StubProvider::new()
                .fetch_details("stub-movie-example_title")
                .await
                .unwrap(),
            needs_review: false,
        },
    )
    .await
    .expect("upsert");

    let service = enrichment_service(pool.clone(), handle.clone()).await;
    let report = service
        .enrich_library(_lib.id, Arc::new(AtomicBool::new(false)))
        .await
        .expect("enrich library");

    assert_eq!(
        report.items_skipped, 0,
        "should not count as skipped (already enriched is pre-filtered)"
    );
    assert_eq!(
        report.items_enriched, 0,
        "already enriched item should not be re-enriched"
    );
}

#[tokio::test]
async fn tv_falls_back_to_tmdb_when_tvdb_has_no_match() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) =
        setup_library_with_item(&handle, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

    struct NotFoundProvider;
    #[async_trait::async_trait]
    impl MatchProvider for NotFoundProvider {
        fn name(&self) -> &'static str {
            "not_found"
        }
        async fn search(
            &self,
            query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Err(ProviderError::NotFound(query.to_string()))
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            unreachable!()
        }
    }

    struct FallbackOkProvider;
    #[async_trait::async_trait]
    impl MatchProvider for FallbackOkProvider {
        fn name(&self) -> &'static str {
            "fallback_ok"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![ProviderSearchResult {
                provider_id: "tmdb-tv-test".into(),
                title: "Show Name".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Tv,
                poster_url: None,
            }])
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Ok(ProviderMetadata {
                provider_id: "tmdb-tv-test".into(),
                title: "Show Name".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Tv,
                runtime: None,
                overview: None,
                poster_url: None,
                provider: "tmdb".into(),
                release_date: None,
                vote_average: None,
                vote_count: None,
                content_rating: None,
                genres: vec![],
                cast: vec![],
                crew: vec![],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
            })
        }
    }

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![Arc::new(NotFoundProvider)])
        .with_match_providers(
            LibraryType::Tv,
            vec![
                Arc::new(NotFoundProvider),   // TVDb → NotFound
                Arc::new(FallbackOkProvider), // TMDb fallback → success
            ],
        )
        .with_match_providers(LibraryType::Music, vec![Arc::new(NotFoundProvider)]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;

    let result = service.enrich_item(item.id.clone(), None).await;
    assert!(result.is_ok(), "fallback to TMDb should succeed");

    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("metadata should exist after fallback");
    assert_eq!(meta.title, "Show Name");
}

#[tokio::test]
async fn music_enrichment_respects_rate_limit() {
    use std::time::Duration;

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let t = test_support::now_secs();
    let lib = test_support::seed_library(&handle, "test-music", LibraryType::Music, "").await;

    // A 1s fetch delay simulates MusicBrainz pacing.
    struct PacedProvider {
        call_count: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl MatchProvider for PacedProvider {
        fn name(&self) -> &'static str {
            "paced"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![ProviderSearchResult {
                provider_id: "mb-paced-test".into(),
                title: "Test Album".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Music,
                poster_url: None,
            }])
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            self.call_count.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_secs(1)).await;
            Ok(ProviderMetadata {
                provider_id: "mb-paced-test".into(),
                title: "Test Album".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Music,
                runtime: None,
                overview: None,
                poster_url: None,
                provider: "musicbrainz".into(),
                release_date: None,
                vote_average: None,
                vote_count: None,
                content_rating: None,
                genres: vec![],
                cast: vec![],
                crew: vec![],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
            })
        }
    }

    let paced = Arc::new(PacedProvider {
        call_count: AtomicUsize::new(0),
    });

    let mut item_ids = Vec::new();
    for i in 1..=2 {
        let file_path = dir.path().join(format!("track{:02}.mp3", i));
        std::fs::write(&file_path, b"test").expect("write");
        let meta = std::fs::metadata(&file_path).expect("metadata");
        let item = media_item::insert(
            &handle,
            &models::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(file_path.to_string_lossy().to_string())
                .size(meta.len() as i64)
                .mtime(
                    meta.modified()
                        .unwrap()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64,
                )
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("insert item");
        item_ids.push(item.id);
    }

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![paced.clone()])
        .with_match_providers(LibraryType::Tv, vec![paced.clone(), paced.clone()])
        .with_match_providers(LibraryType::Music, vec![paced.clone()]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;

    let s1 = service.clone();
    let s2 = service.clone();
    let id1 = item_ids[0].clone();
    let id2 = item_ids[1].clone();

    let start = Instant::now();

    // Concurrency is 1, so the two calls serialize: elapsed ≥ 2 × 1s.
    let (r1, r2) = tokio::join!(s1.enrich_item(id1, None), s2.enrich_item(id2, None));

    let elapsed = start.elapsed();

    r1.expect("first enrichment should succeed");
    r2.expect("second enrichment should succeed");

    assert_eq!(
        paced.call_count.load(Ordering::SeqCst),
        2,
        "both items should be enriched"
    );

    assert!(
        elapsed >= Duration::from_millis(1900),
        "two concurrent 1s requests through semaphore(1) should take ≥ 1.9s, took {:?}",
        elapsed
    );
}

#[tokio::test]
async fn movie_uses_tmdb_only() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;

    // Panics if reached — proves the other providers are never called.
    struct PanicProvider;
    #[async_trait::async_trait]
    impl MatchProvider for PanicProvider {
        fn name(&self) -> &'static str {
            "panic"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            panic!("TVDb/TvFallback/Music provider should not be called for movie enrichment");
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            unreachable!()
        }
    }

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![stub_provider()]) // movie → TMDb (stub)
        .with_match_providers(
            LibraryType::Tv,
            vec![
                Arc::new(PanicProvider), // TV primary
                Arc::new(PanicProvider), // TV fallback
            ],
        )
        .with_match_providers(LibraryType::Music, vec![Arc::new(PanicProvider)]); // music
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;

    let result = service.enrich_item(item.id, None).await;
    assert!(
        result.is_ok(),
        "movie enrichment should succeed: {:?}",
        result.err()
    );
}

#[tokio::test]
async fn tv_uses_tvdb_first_when_match_found() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) =
        setup_library_with_item(&handle, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

    struct PrimaryOkProvider;
    #[async_trait::async_trait]
    impl MatchProvider for PrimaryOkProvider {
        fn name(&self) -> &'static str {
            "primary_ok"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![ProviderSearchResult {
                provider_id: "tvdb-tv-test".into(),
                title: "Show Name".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Tv,
                poster_url: None,
            }])
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Ok(ProviderMetadata {
                provider_id: "tvdb-tv-test".into(),
                title: "Show Name".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Tv,
                runtime: None,
                overview: None,
                poster_url: None,
                provider: "tvdb".into(),
                release_date: None,
                vote_average: None,
                vote_count: None,
                content_rating: None,
                genres: vec![],
                cast: vec![],
                crew: vec![],
                seasons: vec![],
                artist_credits: vec![],
                ..Default::default()
            })
        }
    }

    struct PanicFallbackProvider;
    #[async_trait::async_trait]
    impl MatchProvider for PanicFallbackProvider {
        fn name(&self) -> &'static str {
            "panic_fallback"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            panic!("TMDb fallback should not be called when TVDb succeeds");
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            unreachable!()
        }
    }

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![stub_provider()])
        .with_match_providers(
            LibraryType::Tv,
            vec![
                Arc::new(PrimaryOkProvider),     // TVDb → match
                Arc::new(PanicFallbackProvider), // TMDb fallback (should not be called)
            ],
        )
        .with_match_providers(LibraryType::Music, vec![stub_provider()]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;

    let result = service.enrich_item(item.id, None).await;
    assert!(
        result.is_ok(),
        "TV enrichment via TVDb should succeed: {:?}",
        result.err()
    );
}

#[tokio::test]
async fn needs_review_item_is_re_enriched() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;

    test_support::upsert_media_metadata(
        &db.handle,
        &db.pool,
        UpsertMetadata {
            media_item_id: item.id.clone(),
            metadata: &StubProvider::new()
                .fetch_details("stub-movie-example_title")
                .await
                .unwrap(),
            needs_review: true,
        },
    )
    .await
    .expect("upsert");

    let service = enrichment_service(pool.clone(), handle.clone()).await;
    service
        .enrich_item(item.id.clone(), None)
        .await
        .expect("re-enrichment should succeed");

    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("metadata should exist");
    assert!(
        !meta.needs_review,
        "re-enriched item should no longer be flagged needs_review"
    );
}

#[tokio::test]
async fn tv_fallback_does_not_trigger_on_provider_failure() {
    // TV fallback only activates on NotFound/empty results, never on
    // ProviderFailure or RateLimited — transient errors are not silently retried.
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) =
        setup_library_with_item(&handle, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;

    // TVDb fails: the error must propagate, not fall back.
    struct FailingPrimaryProvider;
    #[async_trait::async_trait]
    impl MatchProvider for FailingPrimaryProvider {
        fn name(&self) -> &'static str {
            "failing_primary"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Err(ProviderError::ProviderFailure("network error".into()))
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            unreachable!()
        }
    }

    struct PanicFallbackProvider;
    #[async_trait::async_trait]
    impl MatchProvider for PanicFallbackProvider {
        fn name(&self) -> &'static str {
            "panic_fallback"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            panic!("TMDb fallback should NOT be called on ProviderFailure");
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            unreachable!()
        }
    }

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![stub_provider()])
        .with_match_providers(
            LibraryType::Tv,
            vec![
                Arc::new(FailingPrimaryProvider), // TVDb → Fails
                Arc::new(PanicFallbackProvider),  // TMDb (should NOT be reached)
            ],
        )
        .with_match_providers(LibraryType::Music, vec![stub_provider()]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;

    let result = service.enrich_item(item.id.clone(), None).await;
    assert!(
        result.is_err(),
        "tv enrichment should fail when primary provider errors"
    );
    match result.unwrap_err() {
        EnrichmentError::Gateway(GatewayError::Aborted(_)) => {}
        other => panic!("expected Gateway(Aborted), got: {other:?}"),
    }
}

#[tokio::test]
async fn provider_failure_writes_filename_title_fallback_but_still_fails() {
    // A failed item must not be left bare: a fallback row with the parsed filename
    // title is written even though enrichment is still reported as a failure.
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;

    struct FailingProvider;
    #[async_trait::async_trait]
    impl MatchProvider for FailingProvider {
        fn name(&self) -> &'static str {
            "failing"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Err(ProviderError::ProviderFailure("down".into()))
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            unreachable!()
        }
    }

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![Arc::new(FailingProvider)])
        .with_match_providers(LibraryType::Tv, vec![stub_provider()])
        .with_match_providers(LibraryType::Music, vec![stub_provider()]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;

    let result = service.enrich_item(item.id.clone(), None).await;
    assert!(result.is_err(), "provider failure must still be an error");

    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("fallback metadata row should be written");
    assert_eq!(meta.provider.as_deref(), Some("fallback"));
    assert!(
        !meta.title.is_empty(),
        "fallback title must not be empty (parsed filename title)"
    );
    assert!(
        !meta.needs_review,
        "fallback must not be flagged needs_review"
    );
    assert!(
        !meta.needs_review,
        "fallback must not be flagged needs_review"
    );
}

#[tokio::test]
async fn failed_reenrich_preserves_a_verified_metadata_row() {
    // With no provider match, a re-enrichment must not replace a verified
    // provider row with a filename fallback.
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;
    let seeded = test_support::seed_media_metadata_with(
        &handle,
        &item.id,
        "Verified Title",
        test_support::SeedMediaMetadata {
            provider: Some("stub".to_owned()),
            ..Default::default()
        },
    )
    .await;

    let service = unmatched_movie_service(pool.clone(), handle).await;
    let err = service
        .enrich_item_or_full(item.id.clone())
        .await
        .expect_err("no provider match must still be a failure");

    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("verified metadata row should still exist");
    assert_eq!(meta.id, seeded.id, "verified row identity must survive");
    assert_eq!(meta.title, "Verified Title", "verified title must survive");
    assert_eq!(
        meta.provider.as_deref(),
        Some("stub"),
        "verified provider must survive"
    );
    assert_eq!(
        meta.updated_at, seeded.updated_at,
        "an untouched row keeps its updated_at"
    );
    assert!(!meta.needs_review);
    assert!(
        err.to_string().contains("verified metadata preserved"),
        "the skip must explain itself, got: {err}"
    );
}

#[tokio::test]
async fn failed_reenrich_preserves_a_verified_episode_metadata_row() {
    // TV and music route through the legacy `enrich_item` write path; the same
    // fallback guard applies there.
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) =
        setup_library_with_item(&handle, LibraryType::Tv, &dir, "Show.Name.S01E02.mkv").await;
    let seeded = test_support::seed_media_metadata_with(
        &handle,
        &item.id,
        "Verified Episode",
        test_support::SeedMediaMetadata {
            provider: Some("stub".to_owned()),
            ..Default::default()
        },
    )
    .await;

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![stub_provider()])
        .with_match_providers(LibraryType::Tv, vec![Arc::new(UnmatchedProvider)])
        .with_match_providers(LibraryType::Music, vec![stub_provider()]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle).await;

    let err = service
        .enrich_item_or_full(item.id.clone())
        .await
        .expect_err("no provider match must still be a failure");
    assert!(
        err.to_string().contains("verified metadata preserved"),
        "the skip must explain itself, got: {err}"
    );

    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("verified episode metadata should still exist");
    assert_eq!(meta.id, seeded.id, "verified row identity must survive");
    assert_eq!(meta.title, "Verified Episode");
    assert_eq!(meta.provider.as_deref(), Some("stub"));
    assert_eq!(
        meta.updated_at, seeded.updated_at,
        "an untouched row keeps its updated_at"
    );
}

#[tokio::test]
async fn unparseable_filename_does_not_replace_verified_metadata() {
    // The unparseable-filename branch writes the file stem as a fallback too;
    // a verified row must survive that path exactly like a provider miss.
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) =
        setup_library_with_item(&handle, LibraryType::Movie, &dir, "12345.mkv").await;
    let seeded = test_support::seed_media_metadata_with(
        &handle,
        &item.id,
        "Verified Title",
        test_support::SeedMediaMetadata {
            provider: Some("stub".to_owned()),
            ..Default::default()
        },
    )
    .await;

    let service = unmatched_movie_service(pool.clone(), handle).await;
    let err = service
        .enrich_item_or_full(item.id.clone())
        .await
        .expect_err("a numeric filename cannot be parsed");

    assert!(
        matches!(err, EnrichmentError::UnparseableFilename(_)),
        "expected UnparseableFilename, got {err:?}"
    );
    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("verified metadata row should still exist");
    assert_eq!(meta.id, seeded.id);
    assert_eq!(meta.title, "Verified Title");
    assert_eq!(meta.provider.as_deref(), Some("stub"));
    assert_eq!(meta.updated_at, seeded.updated_at);
}

#[tokio::test]
async fn failed_reenrich_still_updates_a_fallback_metadata_row() {
    // The guard only protects verified rows: an existing fallback is exactly the
    // row a later failed enrich is supposed to refresh.
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;
    test_support::seed_media_metadata_with(
        &handle,
        &item.id,
        "Old Fallback",
        test_support::SeedMediaMetadata {
            provider: Some("fallback".to_owned()),
            needs_review: true,
            ..Default::default()
        },
    )
    .await;

    let service = unmatched_movie_service(pool.clone(), handle).await;
    service
        .enrich_item_or_full(item.id.clone())
        .await
        .expect_err("no provider match must still be a failure");

    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("fallback row should still exist");
    assert_eq!(
        meta.title, "Example Title",
        "a fallback row must refresh from the filename title"
    );
    assert_eq!(meta.provider.as_deref(), Some("fallback"));
    assert!(
        !meta.needs_review,
        "a non-ambiguous failed enrich clears the review flag"
    );
}

#[tokio::test]
async fn enrich_library_cancellation_stops_early() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let t = test_support::now_secs();
    let lib = test_support::seed_library(&handle, "test-cancel", LibraryType::Movie, "").await;

    for i in 1..=3 {
        let file_path = dir.path().join(format!("Movie{}.mkv", i));
        std::fs::write(&file_path, b"test").expect("write");
        let meta = std::fs::metadata(&file_path).expect("metadata");
        media_item::insert(
            &handle,
            &models::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(file_path.to_string_lossy().to_string())
                .size(meta.len() as i64)
                .mtime(
                    meta.modified()
                        .unwrap()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64,
                )
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("insert item");
    }

    let service = enrichment_service(pool.clone(), handle.clone()).await;

    // Cancelled before the first iteration: nothing may be enriched.
    let cancel = Arc::new(AtomicBool::new(true));
    let report = service
        .enrich_library(lib.id, cancel)
        .await
        .expect("enrich_library should complete without error");

    assert!(report.items_processed > 0, "should have items to process");
    assert_eq!(
        report.items_enriched, 0,
        "no items should be enriched when cancelled"
    );
    assert_eq!(report.items_failed, 0, "cancellation is not a failure");
}

#[tokio::test]
async fn enrich_item_rejects_restricted_items() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;

    test_support::insert_media_metadata(
        &db.handle,
        &models::NewMediaMetadata::builder()
            .media_item_id(item.id.clone())
            .title("Example Title".to_owned())
            .content_rating(Some("R".to_owned()))
            .created_at(test_support::now_secs())
            .updated_at(test_support::now_secs())
            .build()
            .expect("valid NewMediaMetadata"),
    )
    .await
    .expect("insert metadata");

    let service = enrichment_service(pool.clone(), handle.clone()).await;
    let restriction = crate::parental::ContentRestriction::from_max_rating("PG-13");

    let err = service
        .enrich_item(item.id.clone(), Some(&restriction))
        .await
        .expect_err("restricted item must be rejected before any network work");
    assert!(
        matches!(
            err,
            EnrichmentError::Repository(ModelError::MediaItemNotFound(_))
        ),
        "expected MediaItemNotFound, got {err:?}"
    );

    service
        .enrich_item(item.id, None)
        .await
        .expect("unrestricted enrichment should succeed");
}

/// Helper: build a minimal ProviderMetadata with the given provider name.
fn stub_meta(provider_name: &str) -> ProviderMetadata {
    ProviderMetadata {
        provider_id: format!("{provider_name}-1"),
        title: "Test Title".into(),
        year: Some(2020),
        media_type: ProviderMediaType::Movie,
        runtime: None,
        overview: None,
        poster_url: None,
        provider: provider_name.into(),
        release_date: None,
        vote_average: None,
        vote_count: None,
        content_rating: None,
        genres: vec![],
        cast: vec![],
        crew: vec![],
        seasons: vec![],
        artist_credits: vec![],
        ..Default::default()
    }
}

/// Three concurrent calls at 500ms each must finish under the 1.5s serial time.
#[tokio::test]
async fn enrichment_concurrency_parallelises_within_timing_budget() {
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;
    use std::time::Duration;
    use std::time::Instant;

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let lib = test_support::seed_library(&handle, "concurrent-lib", LibraryType::Movie, "").await;

    // 500ms per fetch_details.
    struct SlowProvider {
        call_count: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl MatchProvider for SlowProvider {
        fn name(&self) -> &'static str {
            "slow"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![ProviderSearchResult {
                provider_id: "slow-1".into(),
                title: "Slow Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            }])
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            self.call_count.fetch_add(1, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok(stub_meta("slow"))
        }
    }

    let slow_provider = Arc::new(SlowProvider {
        call_count: AtomicUsize::new(0),
    });
    let slow: Arc<dyn MatchProvider> = slow_provider.clone();

    let mut item_ids = Vec::new();
    for i in 0..3 {
        let filename = format!("Movie {i} (2020).mkv");
        let path = dir.path().join(&filename);
        std::fs::write(&path, b"dummy content").unwrap();
        let item = test_support::seed_media_item(&handle, &lib.id, filename.as_str()).await;
        item_ids.push(item.id);
    }

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![slow.clone()])
        .with_match_providers(LibraryType::Tv, vec![slow.clone(), slow.clone()])
        .with_match_providers(LibraryType::Music, vec![slow.clone()]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await
            .with_max_concurrent(3);

    let start = Instant::now();
    let (r1, r2, r3) = tokio::join!(
        service.enrich_item(item_ids[0].clone(), None),
        service.enrich_item(item_ids[1].clone(), None),
        service.enrich_item(item_ids[2].clone(), None),
    );
    let elapsed = start.elapsed();

    r1.expect("enrich_item 1 should succeed");
    r2.expect("enrich_item 2 should succeed");
    r3.expect("enrich_item 3 should succeed");

    assert_eq!(
        slow_provider.call_count.load(Ordering::SeqCst),
        3,
        "all 3 items should be enriched"
    );
    // Serial would be 3 × 500ms = 1.5s; allow margin for the parallel path.
    assert!(
        elapsed < Duration::from_millis(1500),
        "3 items at 500ms each with max_concurrent=3 should finish in < 1.5s, took {:?}",
        elapsed
    );
}

/// A provider slower than the per-item timeout is marked failed; the loop continues.
#[tokio::test]
async fn per_item_timeout_marks_slow_item_as_failed() {
    use std::time::Duration;

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let lib = test_support::seed_library(&handle, "timeout-lib", LibraryType::Movie, "").await;

    // 5s per fetch_details — far over the 1s timeout.
    struct HangProvider;
    #[async_trait::async_trait]
    impl MatchProvider for HangProvider {
        fn name(&self) -> &'static str {
            "hang"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![ProviderSearchResult {
                provider_id: "hang-1".into(),
                title: "Slow Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            }])
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(stub_meta("hang"))
        }
    }

    let hang: Arc<dyn MatchProvider> = Arc::new(HangProvider);

    let path = dir.path().join("Timeout Movie (2020).mkv");
    std::fs::write(&path, b"dummy content").unwrap();
    test_support::seed_media_item(&handle, &lib.id, "Timeout Movie (2020).mkv").await;

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![hang.clone()])
        .with_match_providers(LibraryType::Tv, vec![hang.clone(), hang.clone()])
        .with_match_providers(LibraryType::Music, vec![hang.clone()]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await
            .with_per_item_timeout(1); // 1s timeout

    let start = std::time::Instant::now();
    let report = service
        .enrich_library(lib.id, Arc::new(AtomicBool::new(false)))
        .await
        .expect("enrich_library should complete");
    let elapsed = start.elapsed();

    assert_eq!(report.items_failed, 1, "item should be marked failed");
    assert_eq!(report.failures.len(), 1, "one failure record");
    assert!(
        report.failures[0].reason.contains("timed out"),
        "failure reason should mention timeout, got: {}",
        report.failures[0].reason
    );
    // The timeout kills at 1s, not 5s, so the loop returns well before the provider.
    assert!(
        elapsed < Duration::from_secs(3),
        "timeout should cut off before the 5s provider finishes, took {:?}",
        elapsed
    );
}

/// Full production path: spawn a pool, enqueue items, let workers enrich them.
#[tokio::test]
async fn worker_pool_processes_enqueued_items() {
    use std::time::Duration;

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let lib = test_support::seed_library(&handle, "pool-test-lib", LibraryType::Movie, "").await;

    struct QuickProvider;
    #[async_trait::async_trait]
    impl MatchProvider for QuickProvider {
        fn name(&self) -> &'static str {
            "quick"
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Ok(vec![ProviderSearchResult {
                provider_id: "quick-1".into(),
                title: "Quick Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            }])
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Ok(stub_meta("quick"))
        }
    }

    let quick: Arc<dyn MatchProvider> = Arc::new(QuickProvider);

    let mut item_ids = Vec::new();
    for i in 0..3 {
        let filename = format!("Movie {i} (2020).mkv");
        let path = dir.path().join(&filename);
        std::fs::write(&path, b"dummy content").unwrap();
        let item = test_support::seed_media_item(&handle, &lib.id, filename.as_str()).await;
        item_ids.push(item.id);
    }

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![quick.clone()])
        .with_match_providers(LibraryType::Tv, vec![quick.clone(), quick.clone()])
        .with_match_providers(LibraryType::Music, vec![quick.clone()]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await
            .with_max_concurrent(2);

    let worker_pool = service.clone().spawn_pool();

    let tasks: Vec<EnrichmentTask> = item_ids
        .iter()
        .map(|id| EnrichmentTask::Item {
            item_id: id.clone(),
            library_id: lib.id.clone(),
            path: String::new(),
            mtime: 0,
            generation: 0,
        })
        .collect();
    worker_pool
        .enqueue(tasks)
        .await
        .expect("enqueue item tasks");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let mut enriched = 0usize;
        for id in &item_ids {
            if media_metadata::find_optional_by_media_item_id(&pool, id.clone())
                .await
                .ok()
                .flatten()
                .is_some()
            {
                enriched += 1;
            }
        }
        if enriched == 3 {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            panic!("workers did not enrich all items within 5s: {enriched}/3 enriched");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    for id in &item_ids {
        let meta = media_metadata::find_optional_by_media_item_id(&pool, id.clone())
            .await
            .expect("query should succeed")
            .expect("item should be enriched");
        assert!(!meta.needs_review, "item should not be flagged for review");
    }
}

/// Tasks enqueued before [`EnrichmentWorkerPool::reset_counters`] must be discarded
/// by workers once the reset bumps the generation.
#[tokio::test]
async fn reset_counters_discards_stale_tasks() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().unwrap();
    let lib = test_support::seed_library(&handle, "gen-reset", LibraryType::Movie, "").await;

    // Blocks until the gate is released, so the test controls worker progress.
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    struct GatedProvider {
        gate: Arc<tokio::sync::Semaphore>,
    }
    #[async_trait::async_trait]
    impl MatchProvider for GatedProvider {
        fn name(&self) -> &'static str {
            "gated"
        }
        fn rate_limit(&self) -> Option<RateLimit> {
            None
        }
        async fn search(
            &self,
            _query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            let _permit = self.gate.acquire().await.unwrap();
            Ok(vec![ProviderSearchResult {
                provider_id: "gtd-1".into(),
                title: "Gated Movie".into(),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                poster_url: None,
            }])
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Ok(stub_meta("gated"))
        }
    }

    let provider: Arc<dyn MatchProvider> = Arc::new(GatedProvider {
        gate: Arc::clone(&gate),
    });
    let gateway = Gateway::new().with_match_providers(LibraryType::Movie, vec![provider.clone()]);
    // One worker so ordering is deterministic.
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await
            .with_max_concurrent(1);
    let worker_pool = service.spawn_pool();

    // 2 "old" items (gen 0) enqueued before the reset, 2 "new" (gen 1) after.
    let mut old_ids = Vec::new();
    let mut new_ids = Vec::new();
    for i in 0..2 {
        let filename = format!("Old {i} (2020).mkv");
        let path = dir.path().join(&filename);
        std::fs::write(&path, b"old").unwrap();
        let item = test_support::seed_media_item(&handle, &lib.id, filename.as_str()).await;
        old_ids.push(item.id);
    }
    for i in 0..2 {
        let filename = format!("New {i} (2020).mkv");
        let path = dir.path().join(&filename);
        std::fs::write(&path, b"new").unwrap();
        let item = test_support::seed_media_item(&handle, &lib.id, filename.as_str()).await;
        new_ids.push(item.id);
    }

    let old_tasks: Vec<EnrichmentTask> = old_ids
        .iter()
        .map(|id| EnrichmentTask::Item {
            item_id: id.clone(),
            library_id: lib.id.clone(),
            path: String::new(),
            mtime: 0,
            generation: 0,
        })
        .collect();
    worker_pool
        .enqueue(old_tasks)
        .await
        .expect("enqueue old tasks");

    // The worker picks up the first old task and blocks in search.
    tokio::time::sleep(Duration::from_millis(100)).await;

    worker_pool.reset_counters(&lib.id);

    let new_tasks: Vec<EnrichmentTask> = new_ids
        .iter()
        .map(|id| EnrichmentTask::Item {
            item_id: id.clone(),
            library_id: lib.id.clone(),
            path: String::new(),
            mtime: 0,
            generation: 0,
        })
        .collect();
    worker_pool
        .enqueue(new_tasks)
        .await
        .expect("enqueue new tasks");

    // The in-flight task completes (its generation was valid when picked), then the
    // worker discards the queued old task (gen 0 ≠ 1) and processes the new ones.
    gate.add_permits(10);

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let mut new_enriched = 0usize;
        for id in &new_ids {
            if media_metadata::find_optional_by_media_item_id(&pool, id.clone())
                .await
                .ok()
                .flatten()
                .is_some()
            {
                new_enriched += 1;
            }
        }
        if new_enriched == 2 {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            let old0 = media_metadata::find_optional_by_media_item_id(&pool, old_ids[0].clone())
                .await
                .ok()
                .flatten()
                .is_some();
            let old1 = media_metadata::find_optional_by_media_item_id(&pool, old_ids[1].clone())
                .await
                .ok()
                .flatten()
                .is_some();
            panic!("new tasks not enriched within 5s: {new_enriched}/2; old0={old0} old1={old1}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // The first old task was in flight, so it may or may not have completed; the
    // second MUST be discarded because its generation check fails after the reset.
    let old1_enriched = media_metadata::find_optional_by_media_item_id(&pool, old_ids[1].clone())
        .await
        .ok()
        .flatten()
        .is_some();
    assert!(
        !old1_enriched,
        "second old task should have been discarded by generation bump"
    );
}

/// `total` must be the fixed batch size, never `tp + pen`, which fluctuates as
/// items are popped from the channel.
#[tokio::test]
async fn enqueued_total_stays_stable_in_progress_events() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().unwrap();
    let lib = test_support::seed_library(&handle, "total-stable", LibraryType::Movie, "").await;

    let mut item_ids = Vec::new();
    for i in 0..3 {
        let filename = format!("Item {i} (2020).mkv");
        let path = dir.path().join(&filename);
        std::fs::write(&path, b"data").unwrap();
        let item = test_support::seed_media_item(&handle, &lib.id, filename.as_str()).await;
        item_ids.push(item.id);
    }

    let captured: Arc<Mutex<Vec<u64>>> = Arc::new(Mutex::new(Vec::new()));
    struct TotalCapture {
        totals: Arc<Mutex<Vec<u64>>>,
    }
    #[async_trait::async_trait]
    impl EventSubscriber for TotalCapture {
        fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
            true
        }
        async fn handle(&self, event: &dyn DomainEvent) {
            if let Some(e) = event
                .as_any()
                .downcast_ref::<crate::events::BulkEnrichmentProgress>()
            {
                self.totals.lock().unwrap().push(e.total);
            }
        }
    }
    let mut bus = EventBus::new();
    bus.subscribe(TotalCapture {
        totals: Arc::clone(&captured),
    });

    let gateway = Gateway::new().with_match_providers(
        LibraryType::Movie,
        vec![Arc::new(StubProvider::new()) as Arc<dyn MatchProvider>],
    );
    let service = EnrichmentService::new_for_test(pool.clone(), gateway, bus, handle.clone())
        .await
        .with_max_concurrent(3);
    let worker_pool = service.spawn_pool();

    let tasks: Vec<EnrichmentTask> = item_ids
        .iter()
        .map(|id| EnrichmentTask::Item {
            item_id: id.clone(),
            library_id: lib.id.clone(),
            path: String::new(),
            mtime: 0,
            generation: 0,
        })
        .collect();
    let expected_total = tasks.len() as u64;
    worker_pool.enqueue(tasks).await.expect("enqueue tasks");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let done = {
            let totals = captured.lock().unwrap();
            !totals.is_empty() && totals.last() == Some(&expected_total)
        };
        if done {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            let totals = captured.lock().unwrap();
            panic!(
                "events never reached total={expected_total} within 5s; captured totals: {totals:?}"
            );
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Every total must be the batch size — never 1, 2, 3 as items are popped.
    let totals = captured.lock().unwrap();
    for (i, &t) in totals.iter().enumerate() {
        assert_eq!(
            t, expected_total,
            "total at event {i} should be {expected_total}, got {t}"
        );
    }
}

/// Show tasks run but never inflate item progress: a library with N items + M shows
/// reports N/N while the show enriches in the background.
#[tokio::test]
async fn show_tasks_do_not_inflate_item_progress() {
    use std::time::Duration;

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().unwrap();

    // Filenames match StubProvider's canned records, so both enrich successfully.
    let movie_lib =
        test_support::seed_library(&handle, "progress-movies", LibraryType::Movie, "").await;
    let mut item_ids = Vec::new();
    for filename in ["Example Title (2010).mkv", "Example Title (1999).mkv"] {
        let path = dir.path().join(filename);
        std::fs::write(&path, b"data").unwrap();
        let item = test_support::seed_media_item(&handle, &movie_lib.id, filename).await;
        item_ids.push(item.id);
    }

    let tv_lib = test_support::seed_library(&handle, "progress-tv", LibraryType::Tv, "").await;
    let t = test_support::now_secs();
    let show = test_support::insert_tv_show(
        &handle,
        &tv_show::NewTvShow {
            library_id: tv_lib.id.clone(),
            title: "Full Test Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    // Capture (library_id, done, total): the show task publishes its own tick, and
    // the two libraries here have different item totals (2 vs 0).
    let captured: Arc<Mutex<Vec<(String, u64, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    struct ProgressCapture {
        events: Arc<Mutex<Vec<(String, u64, u64)>>>,
    }
    #[async_trait::async_trait]
    impl EventSubscriber for ProgressCapture {
        fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
            true
        }
        async fn handle(&self, event: &dyn DomainEvent) {
            if let Some(e) = event
                .as_any()
                .downcast_ref::<crate::events::BulkEnrichmentProgress>()
            {
                self.events
                    .lock()
                    .unwrap()
                    .push((e.library_id.to_string(), e.done, e.total));
            }
        }
    }
    let mut bus = EventBus::new();
    bus.subscribe(ProgressCapture {
        events: Arc::clone(&captured),
    });

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![stub_provider()])
        .with_match_providers(LibraryType::Tv, vec![stub_provider(), stub_provider()]);
    let service = EnrichmentService::new_for_test(pool.clone(), gateway, bus, handle.clone())
        .await
        .with_max_concurrent(3);
    let worker_pool = service.spawn_pool();

    // Item batch then show batch — the shape the orchestrator produces.
    let tasks: Vec<EnrichmentTask> = item_ids
        .iter()
        .map(|id| EnrichmentTask::Item {
            item_id: id.clone(),
            library_id: movie_lib.id.clone(),
            path: String::new(),
            mtime: 0,
            generation: 0,
        })
        .collect();
    worker_pool
        .enqueue(tasks)
        .await
        .expect("enqueue item tasks");
    worker_pool
        .enqueue(vec![EnrichmentTask::Show {
            show_id: show.id.clone(),
            library_id: tv_lib.id.clone(),
        }])
        .await
        .expect("enqueue show task");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let done = {
            let events = captured.lock().unwrap();
            events.iter().map(|(_, done, _)| *done).fold(0, u64::max)
        };
        let show_enriched = tv_show::find_by_id(&pool, show.id.clone())
            .await
            .map(|s| s.poster_url.is_some())
            .unwrap_or(false);
        if done >= 2 && show_enriched {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            panic!(
                "progress never reached done=2 (got {done}) or show never enriched (poster={show_enriched})"
            );
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // The movie library reports the item-only total (2) with done ≤ 2; the show
    // task's tick reports the TV library's item counters, which stay at 0.
    let events = captured.lock().unwrap();
    assert!(!events.is_empty(), "expected at least one progress event");
    let movie_lid = movie_lib.id.to_string();
    let tv_lid = tv_lib.id.to_string();
    for (lid, done, total) in events.iter() {
        if lid == &movie_lid {
            assert_eq!(
                *total, 2,
                "progress total should be the item count (2), got {total}; events: {events:?}"
            );
            assert!(
                *done <= 2,
                "done should never exceed the item count, got {done}"
            );
        } else {
            assert_eq!(
                lid, &tv_lid,
                "unexpected library in progress events: {lid}; events: {events:?}"
            );
            assert_eq!(
                *total, 0,
                "show-only library keeps its item total at 0, got {total}"
            );
            assert_eq!(*done, 0, "show tasks never bump the item done counter");
        }
    }
    assert!(
        events.iter().any(|(lid, _, _)| lid == &tv_lid),
        "show task should publish its own progress tick (D7)"
    );
}

/// With two libraries sharing a pool, events must report per-library counts.
#[tokio::test]
async fn per_library_counters_are_independent() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir_a = TempDir::new().unwrap();
    let dir_b = TempDir::new().unwrap();
    let lib_a = test_support::seed_library(&handle, "lib-a", LibraryType::Movie, "").await;
    let lib_b = test_support::seed_library(&handle, "lib-b", LibraryType::Movie, "").await;

    let mut ids_a = Vec::new();
    let mut ids_b = Vec::new();
    for i in 0..2 {
        let f = format!("A{i}.mkv");
        std::fs::write(dir_a.path().join(&f), b"a").unwrap();
        ids_a.push(
            test_support::seed_media_item(&handle, &lib_a.id, &f)
                .await
                .id,
        );
    }
    for i in 0..3 {
        let f = format!("B{i}.mkv");
        std::fs::write(dir_b.path().join(&f), b"b").unwrap();
        ids_b.push(
            test_support::seed_media_item(&handle, &lib_b.id, &f)
                .await
                .id,
        );
    }

    let captured: Arc<Mutex<Vec<(LibraryId, u64, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    struct Capture {
        events: Arc<Mutex<Vec<(LibraryId, u64, u64)>>>,
    }
    #[async_trait::async_trait]
    impl EventSubscriber for Capture {
        fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
            true
        }
        async fn handle(&self, event: &dyn DomainEvent) {
            if let Some(e) = event
                .as_any()
                .downcast_ref::<crate::events::BulkEnrichmentProgress>()
            {
                self.events
                    .lock()
                    .unwrap()
                    .push((e.library_id.clone(), e.done, e.total));
            }
        }
    }
    let mut bus = EventBus::new();
    bus.subscribe(Capture {
        events: Arc::clone(&captured),
    });

    let gateway = Gateway::new().with_match_providers(
        LibraryType::Movie,
        vec![Arc::new(StubProvider::new()) as Arc<dyn MatchProvider>],
    );
    let service = EnrichmentService::new_for_test(pool.clone(), gateway, bus, handle.clone())
        .await
        .with_max_concurrent(2);
    let worker_pool = service.spawn_pool();

    worker_pool.reset_counters(&lib_a.id);
    let tasks_a: Vec<EnrichmentTask> = ids_a
        .iter()
        .map(|id| EnrichmentTask::Item {
            item_id: id.clone(),
            library_id: lib_a.id.clone(),
            path: String::new(),
            mtime: 0,
            generation: 0,
        })
        .collect();
    worker_pool
        .enqueue(tasks_a)
        .await
        .expect("enqueue lib A tasks");

    worker_pool.reset_counters(&lib_b.id);
    let tasks_b: Vec<EnrichmentTask> = ids_b
        .iter()
        .map(|id| EnrichmentTask::Item {
            item_id: id.clone(),
            library_id: lib_b.id.clone(),
            path: String::new(),
            mtime: 0,
            generation: 0,
        })
        .collect();
    worker_pool
        .enqueue(tasks_b)
        .await
        .expect("enqueue lib B tasks");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (a_done, b_done) = {
            let events = captured.lock().unwrap();
            let a = events
                .iter()
                .filter(|(lid, _, _)| *lid == lib_a.id)
                .map(|(_, done, _)| *done)
                .fold(0, u64::max);
            let b = events
                .iter()
                .filter(|(lid, _, _)| *lid == lib_b.id)
                .map(|(_, done, _)| *done)
                .fold(0, u64::max);
            (a, b)
        };
        if a_done >= 2 && b_done >= 3 {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            panic!("timed out: a_done={a_done}, b_done={b_done}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let events = captured.lock().unwrap();
    for (lid, _, total) in events.iter().filter(|(lid, _, _)| *lid == lib_a.id) {
        assert_eq!(
            *total, 2,
            "lib A event should have total=2, got {total} (library_id={lid})"
        );
    }
    for (lid, _, total) in events.iter().filter(|(lid, _, _)| *lid == lib_b.id) {
        assert_eq!(
            *total, 3,
            "lib B event should have total=3, got {total} (library_id={lid})"
        );
    }
}

#[tokio::test]
async fn enrich_show_populates_show_metadata() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();

    let show = test_support::insert_tv_show(
        &db.handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Test Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");

    let _season = test_support::insert_tv_season(
        &db.handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    // The stub has a fixed "Test Show" record with known metadata.
    let service = enrichment_service(pool.clone(), handle.clone()).await;
    service
        .enrich_show(show.id.clone())
        .await
        .expect("enrich_show should succeed");

    let updated = tv_show::find_by_id(&pool, show.id.clone())
        .await
        .expect("find show");
    assert!(
        updated.poster_url.is_some(),
        "poster_url should be populated"
    );
    assert!(updated.overview.is_some(), "overview should be populated");
    assert!(updated.year.is_some(), "year should be populated");
    assert_eq!(
        updated.provider.as_deref(),
        Some("stub"),
        "provider should be set"
    );

    // Season names come from the provider's seasons list.
    let seasons = tv_season::find_by_show_id(&pool, show.id)
        .await
        .expect("find seasons");
    assert!(!seasons.is_empty());
    assert!(
        seasons.iter().any(|s| s.name.is_some()),
        "at least one season should have a name"
    );
}

#[tokio::test]
async fn manual_apply_forwards_library_language_to_detail_fetch() {
    struct LanguageProbeProvider;

    #[async_trait::async_trait]
    impl MatchProvider for LanguageProbeProvider {
        fn name(&self) -> &'static str {
            "langprobe"
        }
        async fn search(
            &self,
            query: &str,
            _media_type: &LibraryType,
        ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
            Err(ProviderError::NotFound(query.to_owned()))
        }
        async fn fetch_details(
            &self,
            _provider_id: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Err(ProviderError::ProviderFailure(
                "plain fetch_details must not be used for language-aware apply".into(),
            ))
        }
        async fn fetch_details_with_language(
            &self,
            provider_id: &str,
            language: &str,
        ) -> Result<ProviderMetadata, ProviderError> {
            Ok(ProviderMetadata {
                provider_id: provider_id.to_owned(),
                title: format!("Localized {language}"),
                year: Some(2020),
                media_type: ProviderMediaType::Movie,
                provider: "langprobe".into(),
                ..Default::default()
            })
        }
    }

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let (lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Language Probe (2020).mkv",
    )
    .await;
    use crate::write_actor::{SqlValue, TableName, WritePriority};
    handle
        .update(
            WritePriority::Low,
            TableName::Libraries,
            vec!["language"],
            vec![SqlValue::text("ar")],
            vec!["id"],
            vec![SqlValue::text(lib.id.to_string())],
        )
        .await
        .expect("set library language");
    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![Arc::new(LanguageProbeProvider)]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;
    service
        .apply_provider_metadata(item.id.clone(), "langprobe", "probe-1")
        .await
        .expect("manual apply");
    let row = models::media_metadata::find_optional_by_media_item_id(&pool, item.id.clone())
        .await
        .expect("metadata")
        .expect("row");
    assert_eq!(row.title, "Localized ar");
}

#[tokio::test]
async fn manual_apply_replaces_a_verified_movie_match() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;
    let service = enrichment_service(pool.clone(), handle.clone()).await;
    service
        .enrich_item_full(item.id.clone())
        .await
        .expect("initial enrich");

    service
        .apply_provider_metadata(item.id.clone(), "stub", "stub-movie-matrix")
        .await
        .expect("manual apply should succeed");

    let row = models::media_metadata::find_optional_by_media_item_id(&pool, item.id.clone())
        .await
        .expect("find metadata")
        .expect("metadata row");
    assert_eq!(row.provider_id.as_deref(), Some("stub-movie-matrix"));
    assert_eq!(row.year, Some(1999));
    assert!(!row.needs_review);
}

#[tokio::test]
async fn apply_provider_metadata_for_show_writes_show_metadata() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();

    let show = test_support::insert_tv_show(
        &db.handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Full Test Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let season = test_support::insert_tv_season(
        &db.handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");
    let _ = season;

    // The Tv-scoped stub record the apply flow fetches by id.
    let stub = Arc::new(StubProvider::with_custom_data(vec![ProviderMetadata {
        provider_id: "stub-tv-full".into(),
        title: "Full Test Show".into(),
        year: Some(2021),
        media_type: ProviderMediaType::Tv,
        runtime: Some(45),
        overview: Some("A test TV show with full enrichment data.".into()),
        poster_url: Some("https://example.com/posters/tv-full.jpg".into()),
        release_date: Some("2021-05-10".into()),
        vote_average: Some(8.5),
        vote_count: Some(5000),
        content_rating: Some("TV-14".into()),
        provider: "stub".into(),
        genres: vec![],
        cast: vec![],
        crew: vec![],
        seasons: vec![ProviderSeason {
            season_number: 1,
            episode_count: Some(0),
            provider_id: Some("stub-season-1".into()),
            name: Some("Season 1".into()),
            poster_url: None,
            overview: None,
            ..Default::default()
        }],
        artist_credits: vec![],
        ..Default::default()
    }]));
    let gateway = Gateway::new().with_match_providers(LibraryType::Tv, vec![stub]);
    let service = EnrichmentService::new(pool.clone(), gateway, EventBus::new(), handle.clone());

    service
        .apply_provider_metadata_for_show(show.id.clone(), "stub", "stub-tv-full")
        .await
        .expect("apply show metadata should succeed");

    let updated = tv_show::find_by_id(&pool, show.id.clone())
        .await
        .expect("find show");
    assert_eq!(updated.title, "Full Test Show");
    assert_eq!(updated.provider.as_deref(), Some("stub"));
    assert_eq!(updated.provider_id.as_deref(), Some("stub-tv-full"));
    assert!(updated.poster_url.is_some());
    assert!(updated.overview.is_some());

    let seasons = tv_season::find_by_show_id(&pool, show.id)
        .await
        .expect("seasons");
    assert!(seasons.iter().any(|s| s.name.is_some()));
}

#[tokio::test]
async fn manual_apply_via_second_provider_replaces_first_identity() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();

    let show = test_support::insert_tv_show(
        &db.handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Example Title".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let season = test_support::insert_tv_season(
        &db.handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");
    let _ = season;

    // ScriptedProvider's configurable `name` gives two genuinely different providers.
    let prov_a = Arc::new(ScriptedProvider {
        title: "Example Title",
        provider: "provA",
        movie_key: "tvdb-tv-101",
        person_key: "p-1",
        person_name: "Actor A",
        person_remotes: vec![mariner_providers::ProviderRemoteId {
            source: "imdb".into(),
            id: "tt0460649".into(),
        }],
    }) as Arc<dyn MatchProvider>;
    let prov_b = Arc::new(ScriptedProvider {
        title: "Example Title",
        provider: "provB",
        movie_key: "tmdb-tv-201",
        person_key: "p-2",
        person_name: "Actor B",
        person_remotes: vec![mariner_providers::ProviderRemoteId {
            source: "imdb".into(),
            id: "tt0460649".into(),
        }],
    }) as Arc<dyn MatchProvider>;

    let gateway_a = Gateway::new().with_match_providers(LibraryType::Tv, vec![prov_a.clone()]);
    let service_a =
        EnrichmentService::new_for_test(pool.clone(), gateway_a, EventBus::new(), handle.clone())
            .await;
    service_a
        .enrich_show_full(show.id.clone())
        .await
        .expect("enrich via provA");

    let gateway_b = Gateway::new().with_match_providers(LibraryType::Tv, vec![prov_b]);
    let service_b =
        EnrichmentService::new_for_test(pool.clone(), gateway_b, EventBus::new(), handle.clone())
            .await;
    service_b
        .apply_provider_metadata_for_show(show.id.clone(), "provB", "tmdb-tv-201")
        .await
        .expect("apply via provB");

    // Provider names are lowercased at the registry boundary.
    let ids = mariner_db::models::provider_id::find_ids_for_entity(
        &pool,
        mariner_db::models::provider_id::ProviderIdEntity::Show,
        &show.id.to_string(),
    )
    .await
    .expect("show ids");
    assert!(
        !ids.iter()
            .any(|r| r.provider == "prova" && r.provider_key == "tvdb-tv-101"),
        "superseded id kept: {ids:?}"
    );
    assert!(
        ids.iter()
            .any(|r| r.provider == "provb" && r.provider_key == "tmdb-tv-201"),
        "provB id recorded: {ids:?}"
    );
}

mod replacement;

/// Insert an episode item linked to a season; the season row carries the number.
async fn insert_episode_item(
    handle: &WriteActorHandle,
    library_id: &LibraryId,
    season_id: &crate::SeasonId,
    episode_number: i64,
    path: &str,
) -> ItemId {
    let t = test_support::now_secs();
    media_item::insert(
        handle,
        &models::NewMediaItem::builder()
            .library_id(library_id.clone())
            .path(path.to_owned())
            .size(1024)
            .mtime(t)
            .season_id(Some(season_id.clone()))
            .episode_number(Some(episode_number))
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .unwrap(),
    )
    .await
    .expect("insert episode item")
    .id
}

#[tokio::test]
async fn enrich_show_full_writes_show_seasons_episodes_and_provider_ids() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();

    let show = test_support::insert_tv_show(
        &db.handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Full Test Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let s1 = test_support::insert_tv_season(
        &db.handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season 1");
    let _s2 = test_support::insert_tv_season(
        &db.handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 2,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season 2");
    let s2 = _s2;

    // S1E1/S1E2/S2E1 match provider episodes; S2E3 has none and must be skipped.
    let ep_1a = insert_episode_item(&handle, &lib.id, &s1.id, 1, "/episodes/s1e1.mkv").await;
    let ep_1b = insert_episode_item(&handle, &lib.id, &s1.id, 2, "/episodes/s1e2.mkv").await;
    let ep_2a = insert_episode_item(&handle, &lib.id, &s2.id, 1, "/episodes/s2e1.mkv").await;
    let _ep_2x = insert_episode_item(&handle, &lib.id, &s2.id, 3, "/episodes/s2e3.mkv").await;

    // A verified row for S1E1 — the full path must not clobber it.
    test_support::insert_media_metadata(
        &handle,
        &media_metadata::NewMediaMetadata::builder()
            .media_item_id(ep_1a.clone())
            .title("My Override Title".to_owned())
            .provider(Some("user".to_owned()))
            .created_at(t)
            .updated_at(t)
            .build()
            .unwrap(),
    )
    .await
    .expect("pre-seed verified metadata");

    // A flagged row for S1E2 — the guarded write may overwrite it, and doing so
    // must clear the flag: definitive show-tree metadata never needs review.
    test_support::insert_media_metadata(
        &handle,
        &media_metadata::NewMediaMetadata::builder()
            .media_item_id(ep_1b.clone())
            .title("Old Flagged Title".to_owned())
            .provider(Some("stub".to_owned()))
            .needs_review(true)
            .created_at(t)
            .updated_at(t)
            .build()
            .unwrap(),
    )
    .await
    .expect("pre-seed needs-review metadata");

    let service = enrichment_service(pool.clone(), handle.clone()).await;
    let result = service
        .enrich_show_full(show.id.clone())
        .await
        .expect("enrich_show_full should succeed");

    assert_eq!(result.shows_updated, 1);
    assert_eq!(result.seasons_updated, 2, "both seasons updated");
    assert_eq!(
        result.episodes_written, 2,
        "S1E2 + S2E1 written; S1E1 clobber-guarded; S2E3 unmapped"
    );

    let updated = tv_show::find_by_id(&pool, show.id.clone())
        .await
        .expect("find show");
    assert_eq!(updated.provider.as_deref(), Some("stub"));
    assert_eq!(updated.provider_id.as_deref(), Some("stub-tv-full"));
    assert!(updated.poster_url.is_some());

    let seasons = tv_season::find_by_show_id(&pool, show.id.clone())
        .await
        .expect("find seasons");
    assert!(
        seasons
            .iter()
            .any(|s| s.name.as_deref() == Some("Season 1")),
        "season 1 should get its provider name"
    );

    // S1E1 kept the user's verified row.
    let s1e1 = media_metadata::find_optional_by_media_item_id(&pool, ep_1a.clone())
        .await
        .expect("query S1E1 metadata")
        .expect("S1E1 metadata should exist");
    assert_eq!(s1e1.title, "My Override Title");
    assert_eq!(s1e1.provider.as_deref(), Some("user"));

    let s1e2 = media_metadata::find_optional_by_media_item_id(&pool, ep_1b.clone())
        .await
        .expect("query S1E2 metadata")
        .expect("S1E2 metadata should be written");
    assert_eq!(s1e2.title, "The Sequel");
    assert!(
        !s1e2.needs_review,
        "overwriting a flagged row must clear needs_review"
    );
    let s2e1 = media_metadata::find_optional_by_media_item_id(&pool, ep_2a.clone())
        .await
        .expect("query S2E1 metadata")
        .expect("S2E1 metadata should be written");
    assert_eq!(s2e1.title, "Arcade");

    // Provider ids recorded for the show and every matched episode.
    let show_ids = mariner_db::models::provider_id::find_ids_for_entity(
        &pool,
        mariner_db::models::provider_id::ProviderIdEntity::Show,
        &show.id.to_string(),
    )
    .await
    .expect("show provider ids");
    assert!(
        show_ids
            .iter()
            .any(|r| r.provider == "stub" && r.provider_key == "stub-tv-full"),
        "show should have a canonical provider-id row"
    );

    for (item, key) in [
        (ep_1a.clone(), "stub-ep-101"),
        (ep_1b.clone(), "stub-ep-102"),
        (ep_2a.clone(), "stub-ep-201"),
    ] {
        let rows = mariner_db::models::provider_id::find_ids_for_entity(
            &pool,
            mariner_db::models::provider_id::ProviderIdEntity::Episode,
            &item.to_string(),
        )
        .await
        .expect("episode provider ids");
        assert!(
            rows.iter()
                .any(|r| r.provider == "stub" && r.provider_key == key),
            "episode {item} should carry provider-id row {key}"
        );
    }

    let trailers: Vec<(String, String)> =
        sqlx::query_as("SELECT name, url FROM tv_show_trailers WHERE show_id = ?1")
            .bind(show.id.clone())
            .fetch_all(&pool)
            .await
            .expect("query show trailers");
    assert_eq!(trailers.len(), 1, "one show trailer persisted");
    assert_eq!(trailers[0].0, "Official Trailer");
    assert_eq!(trailers[0].1, "https://www.youtube.com/watch?v=dQw4w9WgXcQ");

    // Season-1 trailer persisted — seasons are first-class, same capture as shows.
    let season_trailers: Vec<(String, String)> =
        sqlx::query_as("SELECT name, url FROM tv_season_trailers WHERE season_id = ?1")
            .bind(s1.id.clone())
            .fetch_all(&pool)
            .await
            .expect("query season trailers");
    assert_eq!(season_trailers.len(), 1, "one season-1 trailer persisted");
    assert_eq!(season_trailers[0].0, "Season 1 Trailer");
    assert_eq!(
        season_trailers[0].1,
        "https://www.youtube.com/watch?v=season1"
    );

    // Seasons are first-class in the registry.
    let season_ids = mariner_db::models::provider_id::find_ids_for_entity(
        &pool,
        mariner_db::models::provider_id::ProviderIdEntity::Season,
        &s1.id.to_string(),
    )
    .await
    .expect("season provider ids");
    assert!(
        season_ids
            .iter()
            .any(|r| r.provider == "stub" && r.provider_key == "stub-season-1"),
        "season 1 should carry its canonical provider-id row"
    );

    // Show genres/companies attach to EVERY matched episode: join tables live at
    // the media_item_id level, so browse derives show membership from episode tags.
    let genre_rows: Vec<(String,)> = sqlx::query_as("SELECT id FROM genres WHERE name = ?1")
        .bind("Drama")
        .fetch_all(&pool)
        .await
        .expect("query genre");
    assert_eq!(genre_rows.len(), 1, "genre reconciled exactly once");
    let genre_id = genre_rows[0].0.clone();

    let company_rows: Vec<(String,)> = sqlx::query_as("SELECT id FROM companies WHERE name = ?1")
        .bind("Test Studios")
        .fetch_all(&pool)
        .await
        .expect("query company");
    assert_eq!(company_rows.len(), 1, "company reconciled exactly once");
    let company_id = company_rows[0].0.clone();

    for (item, label) in [
        (ep_1a.clone(), "S1E1"),
        (ep_1b.clone(), "S1E2"),
        (ep_2a.clone(), "S2E1"),
    ] {
        let genre_tags: Vec<(String,)> =
            sqlx::query_as("SELECT genre_id FROM media_item_genres WHERE media_item_id = ?1")
                .bind(item.to_string())
                .fetch_all(&pool)
                .await
                .expect("query episode genre tags");
        assert_eq!(
            genre_tags.len(),
            1,
            "{label}: show genre must attach to the episode"
        );
        assert_eq!(genre_tags[0].0, genre_id);

        let company_tags: Vec<(String,)> =
            sqlx::query_as("SELECT company_id FROM media_item_companies WHERE media_item_id = ?1")
                .bind(item.to_string())
                .fetch_all(&pool)
                .await
                .expect("query episode company tags");
        assert_eq!(
            company_tags.len(),
            1,
            "{label}: show company must attach to the episode"
        );
        assert_eq!(company_tags[0].0, company_id);
    }

    // Genre and company also carry provider-id rows in the registry.
    let genre_ids = mariner_db::models::provider_id::find_ids_for_entity(
        &pool,
        mariner_db::models::provider_id::ProviderIdEntity::Genre,
        &genre_id,
    )
    .await
    .expect("genre provider ids");
    assert!(
        genre_ids
            .iter()
            .any(|r| r.provider == "stub" && r.provider_key == "18"),
        "genre should carry its provider-id row"
    );

    let company_ids = mariner_db::models::provider_id::find_ids_for_entity(
        &pool,
        mariner_db::models::provider_id::ProviderIdEntity::Company,
        &company_id,
    )
    .await
    .expect("company provider ids");
    assert!(
        company_ids
            .iter()
            .any(|r| r.provider == "stub" && r.provider_key == "999"),
        "company should carry its provider-id row"
    );
}

/// Providers routinely omit episode names (TVDb returns null for many non-English
/// series). The row is kept with an EMPTY title as the "unnamed" marker so the
/// client renders its own localized "Episode N", and the read path tolerates it.
#[tokio::test]
async fn unnamed_provider_episodes_store_empty_title_marker() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();

    let show = test_support::insert_tv_show(
        &db.handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Unnamed Episodes Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let season = test_support::insert_tv_season(
        &db.handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    // S1E3 has no provider name; S1E4 does.
    let ep_3 = insert_episode_item(&handle, &lib.id, &season.id, 3, "/episodes/s1e3.mkv").await;
    let ep_4 = insert_episode_item(&handle, &lib.id, &season.id, 4, "/episodes/s1e4.mkv").await;

    let record = ProviderMetadata {
        provider_id: "stub-tv-unnamed".into(),
        title: "Unnamed Episodes Show".into(),
        year: Some(2020),
        media_type: ProviderMediaType::Tv,
        overview: Some("A show whose episodes have no names.".into()),
        poster_url: Some("https://example.com/posters/unnamed.jpg".into()),
        provider: "stub".into(),
        seasons: vec![mariner_providers::ProviderSeason {
            season_number: 1,
            episode_count: Some(2),
            provider_id: Some("stub-season-1".into()),
            name: Some("Season 1".into()),
            poster_url: None,
            overview: None,
            episodes: vec![
                mariner_providers::ProviderEpisode {
                    season_number: 1,
                    episode_number: 3,
                    name: None, // the TVDb-shaped gap
                    provider_id: Some("stub-ep-103".into()),
                    still_url: Some("https://example.com/stills/s1e3.jpg".into()),
                    overview: Some("Still has an overview.".into()),
                    ..Default::default()
                },
                mariner_providers::ProviderEpisode {
                    season_number: 1,
                    episode_number: 4,
                    name: Some("Named Episode".into()),
                    provider_id: Some("stub-ep-104".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }],
        ..Default::default()
    };
    let stub: Arc<dyn MatchProvider> = Arc::new(StubProvider::with_custom_data(vec![record]));
    let gateway = Gateway::new().with_match_providers(LibraryType::Tv, vec![stub]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle).await;

    let result = service
        .enrich_show_full(show.id.clone())
        .await
        .expect("enrich_show_full should succeed");
    assert_eq!(result.episodes_written, 2);

    // Empty title is the "unnamed" marker — never a hardcoded English string.
    let m3 = media_metadata::find_optional_by_media_item_id(&pool, ep_3.clone())
        .await
        .expect("query S1E3 metadata")
        .expect("S1E3 metadata should be written");
    assert_eq!(m3.title, "");
    assert_eq!(m3.overview.as_deref(), Some("Still has an overview."));

    // The read path tolerates the empty title — this was the original 422.
    let effective = mariner_db::models::metadata_override::effective_metadata_batch(
        &pool,
        std::slice::from_ref(&ep_3),
    )
    .await
    .expect("effective metadata must build for an unnamed episode");
    assert_eq!(effective.get(&ep_3).map(|m| m.title.as_str()), Some(""));

    let m4 = media_metadata::find_optional_by_media_item_id(&pool, ep_4)
        .await
        .expect("query S1E4 metadata")
        .expect("S1E4 metadata should be written");
    assert_eq!(m4.title, "Named Episode");
}

#[tokio::test]
async fn two_shows_in_one_library_with_same_episode_numbers_never_cross_write() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "TV", LibraryType::Tv, "").await;
    let t = test_support::now_secs();

    // Two shows with an S1E1 file each: a match scoped only by (library, season,
    // episode) would write show A's metadata onto show B's file.
    let show_a = test_support::insert_tv_show(
        &handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Alpha".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show A");
    let show_b = test_support::insert_tv_show(
        &handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Beta".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show B");
    let s1_a = test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show_a.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("season A");
    let s1_b = test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show_b.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("season B");
    let ep_a = insert_episode_item(&handle, &lib.id, &s1_a.id, 1, "/shows/alpha/s1e1.mkv").await;
    let ep_b = insert_episode_item(&handle, &lib.id, &s1_b.id, 1, "/shows/beta/s1e1.mkv").await;

    // Two distinct TV records — own show, own S1E1, own provider ids — with titles
    // matching the seeded shows so resolution picks the right record.
    let alpha = ProviderMetadata {
        provider_id: "alpha-tv".into(),
        title: "Alpha".into(),
        year: Some(2021),
        media_type: ProviderMediaType::Tv,
        provider: "stub".into(),
        seasons: vec![ProviderSeason {
            season_number: 1,
            provider_id: Some("alpha-season-1".into()),
            name: Some("Season 1".into()),
            episodes: vec![mariner_providers::ProviderEpisode {
                season_number: 1,
                episode_number: 1,
                name: Some("Alpha Pilot".into()),
                provider_id: Some("alpha-ep-1".into()),
                remote_ids: vec![mariner_providers::ProviderRemoteId {
                    source: "imdb".into(),
                    id: "tt1111111".into(),
                }],
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let beta = ProviderMetadata {
        provider_id: "beta-tv".into(),
        title: "Beta".into(),
        year: Some(2022),
        media_type: ProviderMediaType::Tv,
        provider: "stub".into(),
        seasons: vec![ProviderSeason {
            season_number: 1,
            provider_id: Some("beta-season-1".into()),
            name: Some("Season 1".into()),
            episodes: vec![mariner_providers::ProviderEpisode {
                season_number: 1,
                episode_number: 1,
                name: Some("Beta Pilot".into()),
                provider_id: Some("beta-ep-1".into()),
                remote_ids: vec![mariner_providers::ProviderRemoteId {
                    source: "imdb".into(),
                    id: "tt2222222".into(),
                }],
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let stub = StubProvider::with_custom_data(vec![alpha, beta]);
    let gateway = Gateway::new().with_match_providers(LibraryType::Tv, vec![Arc::new(stub)]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;

    service
        .enrich_show_full(show_a.id.clone())
        .await
        .expect("enrich Alpha");
    service
        .enrich_show_full(show_b.id.clone())
        .await
        .expect("enrich Beta");

    // Each file carries its own show's episode metadata — no cross-write.
    let md_a = media_metadata::find_optional_by_media_item_id(&pool, ep_a.clone())
        .await
        .expect("query md A")
        .expect("md A written");
    assert_eq!(
        md_a.title, "Alpha Pilot",
        "show A's file must carry show A's episode metadata"
    );
    let md_b = media_metadata::find_optional_by_media_item_id(&pool, ep_b.clone())
        .await
        .expect("query md B")
        .expect("md B written");
    assert_eq!(
        md_b.title, "Beta Pilot",
        "show B's file must carry show B's episode metadata"
    );

    // Each show's episode ids (own key + IMDb remote) land only on its own file.
    use mariner_db::models::provider_id::ProviderIdEntity;
    let ids_a = mariner_db::models::provider_id::find_ids_for_entity(
        &pool,
        ProviderIdEntity::Episode,
        &ep_a.to_string(),
    )
    .await
    .expect("ids A");
    assert!(
        ids_a.iter().any(|r| r.provider_key == "alpha-ep-1"),
        "ep A must carry alpha-ep-1"
    );
    assert!(
        !ids_a.iter().any(|r| r.provider_key == "beta-ep-1"),
        "ep A must NOT carry beta-ep-1 (cross-show write)"
    );
    assert!(
        ids_a
            .iter()
            .any(|r| r.provider == "imdb" && r.provider_key == "tt1111111")
    );
    assert!(
        !ids_a.iter().any(|r| r.provider_key == "tt2222222"),
        "ep A must NOT carry Beta's IMDb id"
    );

    let ids_b = mariner_db::models::provider_id::find_ids_for_entity(
        &pool,
        ProviderIdEntity::Episode,
        &ep_b.to_string(),
    )
    .await
    .expect("ids B");
    assert!(
        ids_b.iter().any(|r| r.provider_key == "beta-ep-1"),
        "ep B must carry beta-ep-1"
    );
    assert!(
        !ids_b.iter().any(|r| r.provider_key == "alpha-ep-1"),
        "ep B must NOT carry alpha-ep-1 (cross-show write)"
    );
    assert!(
        ids_b
            .iter()
            .any(|r| r.provider == "imdb" && r.provider_key == "tt2222222")
    );
    assert!(
        !ids_b.iter().any(|r| r.provider_key == "tt1111111"),
        "ep B must NOT carry Alpha's IMDb id"
    );
}
/// Poll `library.enrichment_status` until it equals `expected` (or panic).
async fn await_enrichment_status(pool: &SqlitePool, lib: &models::Library, expected: &str) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let stored = library::find_by_id(pool, lib.id.clone())
            .await
            .expect("find library");
        if stored.enrichment_status.as_str() == expected {
            return;
        }
        if tokio::time::Instant::now() > deadline {
            panic!(
                "enrichment_status never reached {expected:?}, last: {:?}",
                stored.enrichment_status.as_str()
            );
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

/// A provider whose `search` blocks until a gate is released.
struct GatedProvider {
    gate: Arc<tokio::sync::Semaphore>,
}
#[async_trait::async_trait]
impl MatchProvider for GatedProvider {
    fn name(&self) -> &'static str {
        "gated"
    }
    async fn search(
        &self,
        _query: &str,
        _media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        let _permit = self
            .gate
            .acquire()
            .await
            .map_err(|_| ProviderError::ProviderFailure("gate closed".into()))?;
        Ok(vec![ProviderSearchResult {
            provider_id: "gated-1".into(),
            title: "Gated".into(),
            year: Some(2020),
            media_type: ProviderMediaType::Tv,
            poster_url: None,
        }])
    }
    async fn fetch_details(&self, _provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        Ok(stub_meta("gated"))
    }
}

/// A provider that panics in `search` — exercises the show panic arm.
struct PanicProvider;
#[async_trait::async_trait]
impl MatchProvider for PanicProvider {
    fn name(&self) -> &'static str {
        "panic"
    }
    async fn search(
        &self,
        _query: &str,
        _media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        panic!("show enrichment search panicked")
    }
    async fn fetch_details(&self, _provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        unreachable!()
    }
}

/// An item run lands on 'done' with the final item-only counters.
#[tokio::test]
async fn pool_stamps_done_with_final_counters_after_item_run() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().unwrap();
    let lib = test_support::seed_library(&handle, "done-counters", LibraryType::Movie, "").await;

    let mut item_ids = Vec::new();
    for filename in ["Example Title (2010).mkv", "Example Title (1999).mkv"] {
        let path = dir.path().join(filename);
        std::fs::write(&path, b"data").unwrap();
        let item = test_support::seed_media_item(&handle, &lib.id, filename).await;
        item_ids.push(item.id);
    }

    let gateway = Gateway::new().with_match_providers(
        LibraryType::Movie,
        vec![Arc::new(StubProvider::new()) as Arc<dyn MatchProvider>],
    );
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await
            .with_max_concurrent(2);
    let worker_pool = service.spawn_pool();

    // The orchestrator's sequence: note_run_started → 'running' write → enqueue.
    worker_pool.note_run_started(&lib.id);
    handle
        .update(
            mariner_db::write_actor::WritePriority::Low,
            mariner_db::write_actor::TableName::Libraries,
            vec!["enrichment_status", "enrichment_total"],
            vec![
                mariner_db::write_actor::SqlValue::text("running"),
                mariner_db::write_actor::SqlValue::integer(2),
            ],
            vec!["id"],
            vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
        )
        .await
        .expect("stamp running");
    let tasks: Vec<EnrichmentTask> = item_ids
        .iter()
        .map(|id| EnrichmentTask::Item {
            item_id: id.clone(),
            library_id: lib.id.clone(),
            path: String::new(),
            mtime: 0,
            generation: 0,
        })
        .collect();
    worker_pool.enqueue(tasks).await.expect("enqueue");

    await_enrichment_status(&pool, &lib, "done").await;

    let stored = library::find_by_id(&pool, lib.id.clone())
        .await
        .expect("find");
    assert_eq!(stored.enrichment_status, PipelineStatus::Done);
    assert_eq!(stored.enrichment_done, 2);
    assert_eq!(stored.enrichment_total, 2);
    assert_eq!(stored.enrichment_failed, 0);
    assert!(!worker_pool.active(&lib.id), "run finalized → not busy");
}

/// Show-only run: `enrichment_total` stays 0 and the status stays 'running' until
/// the show finishes (`pending_shows` gates it), then writes done(0,0,0).
#[tokio::test]
async fn show_only_run_stays_running_until_show_finishes() {
    use std::time::Duration;

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "show-only", LibraryType::Tv, "").await;
    let t = test_support::now_secs();
    let show = test_support::insert_tv_show(
        &handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Gated Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    let gateway = Gateway::new().with_match_providers(
        LibraryType::Tv,
        vec![Arc::new(GatedProvider { gate: gate.clone() }) as Arc<dyn MatchProvider>],
    );

    // Capture the terminal tick: `run_complete=true` is the frontend's "run is
    // over" signal, since a show-first run reports done=0/total=0 on every tick.
    let captured: Arc<Mutex<Vec<(bool, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    struct TerminalCapture {
        events: Arc<Mutex<Vec<(bool, u64)>>>,
        terminal: Arc<tokio::sync::Notify>,
    }
    #[async_trait::async_trait]
    impl EventSubscriber for TerminalCapture {
        fn interested_in(&self, _event: &dyn DomainEvent) -> bool {
            true
        }
        async fn handle(&self, event: &dyn DomainEvent) {
            if let Some(e) = event.as_any().downcast_ref::<BulkEnrichmentProgress>() {
                self.events
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .push((e.run_complete, e.episodes_written));
                if e.run_complete {
                    self.terminal.notify_one();
                }
            }
        }
    }
    let mut bus = EventBus::new();
    let terminal = Arc::new(tokio::sync::Notify::new());
    bus.subscribe(TerminalCapture {
        events: Arc::clone(&captured),
        terminal: Arc::clone(&terminal),
    });

    let service = EnrichmentService::new_for_test(pool.clone(), gateway, bus, handle.clone())
        .await
        .with_max_concurrent(1);
    let worker_pool = service.spawn_pool();

    worker_pool.note_run_started(&lib.id);
    handle
        .update(
            mariner_db::write_actor::WritePriority::Low,
            mariner_db::write_actor::TableName::Libraries,
            vec!["enrichment_status", "enrichment_total"],
            vec![
                mariner_db::write_actor::SqlValue::text("running"),
                mariner_db::write_actor::SqlValue::integer(0),
            ],
            vec!["id"],
            vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
        )
        .await
        .expect("stamp running");
    worker_pool
        .enqueue(vec![EnrichmentTask::Show {
            show_id: show.id.clone(),
            library_id: lib.id.clone(),
        }])
        .await
        .expect("enqueue show");

    // With 0 items, items_done is trivially true — so shows_done is what gates.
    let mid = library::find_by_id(&pool, lib.id.clone())
        .await
        .expect("find");
    assert_eq!(
        mid.enrichment_status,
        PipelineStatus::Running,
        "status must stay running while the show is in flight"
    );
    assert_eq!(
        mid.enrichment_total, 0,
        "show-only run keeps item total at 0"
    );
    assert!(worker_pool.active(&lib.id));

    gate.add_permits(1);
    // The status commit precedes event delivery, so wait for the later boundary.
    tokio::time::timeout(Duration::from_secs(5), terminal.notified())
        .await
        .expect("show-only run never published terminal progress");

    let stored = library::find_by_id(&pool, lib.id.clone())
        .await
        .expect("find");
    assert_eq!(stored.enrichment_status, PipelineStatus::Done);
    assert_eq!(stored.enrichment_done, 0);
    assert_eq!(stored.enrichment_total, 0);
    assert_eq!(stored.enrichment_failed, 0);
    assert_eq!(
        stored.enrichment_episodes_written, 0,
        "the persisted episodes-written counter finalizes with the run"
    );
    assert!(!worker_pool.active(&lib.id));

    let events = captured.lock().unwrap();
    assert!(
        events.iter().any(|(complete, _)| *complete),
        "finalize must publish a run_complete=true tick, captured: {events:?}"
    );
    assert_eq!(
        events.last(),
        Some(&(true, 0)),
        "last tick must be the terminal one (no episodes in the gated run)"
    );
}

/// A panicked final item task must still finalize the run: the panic arm bumps the
/// counters and calls `maybe_finalize`, or the status sticks at 'running'.
#[tokio::test]
async fn panicked_final_item_task_still_finalizes_run() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().unwrap();
    let lib = test_support::seed_library(&handle, "panic-item", LibraryType::Movie, "").await;

    let path = dir.path().join("Panic Item (2020).mkv");
    std::fs::write(&path, b"data").unwrap();
    let item = test_support::seed_media_item(&handle, &lib.id, "Panic Item (2020).mkv").await;

    // The movie provider panics in search, so the single item task panics.
    let gateway = Gateway::new().with_match_providers(
        LibraryType::Movie,
        vec![Arc::new(PanicProvider) as Arc<dyn MatchProvider>],
    );
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await
            .with_max_concurrent(1);
    let worker_pool = service.spawn_pool();

    worker_pool.note_run_started(&lib.id);
    handle
        .update(
            mariner_db::write_actor::WritePriority::Low,
            mariner_db::write_actor::TableName::Libraries,
            vec!["enrichment_status", "enrichment_total"],
            vec![
                mariner_db::write_actor::SqlValue::text("running"),
                mariner_db::write_actor::SqlValue::integer(1),
            ],
            vec!["id"],
            vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
        )
        .await
        .expect("stamp running");
    worker_pool
        .enqueue(vec![EnrichmentTask::Item {
            item_id: item.id,
            library_id: lib.id.clone(),
            path: String::new(),
            mtime: 0,
            generation: 0,
        }])
        .await
        .expect("enqueue item");

    await_enrichment_status(&pool, &lib, "done").await;
    let stored = library::find_by_id(&pool, lib.id.clone())
        .await
        .expect("find");
    assert_eq!(stored.enrichment_status, PipelineStatus::Done);
    assert_eq!(
        stored.enrichment_done, 1,
        "the panicked item counted as processed"
    );
    assert_eq!(
        stored.enrichment_failed, 1,
        "the panicked item counted as failed"
    );
    assert!(!worker_pool.active(&lib.id));
}

/// A panicked show task must decrement `pending_shows` and let the run finalize —
/// otherwise the status sticks at 'running' and re-scans 409 until a restart.
#[tokio::test]
async fn panicked_show_task_still_finalizes_run() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "panic-show", LibraryType::Tv, "").await;
    let t = test_support::now_secs();
    let show = test_support::insert_tv_show(
        &handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Panic Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    let gateway = Gateway::new().with_match_providers(
        LibraryType::Tv,
        vec![Arc::new(PanicProvider) as Arc<dyn MatchProvider>],
    );
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await
            .with_max_concurrent(1);
    let worker_pool = service.spawn_pool();

    worker_pool.note_run_started(&lib.id);
    handle
        .update(
            mariner_db::write_actor::WritePriority::Low,
            mariner_db::write_actor::TableName::Libraries,
            vec!["enrichment_status", "enrichment_total"],
            vec![
                mariner_db::write_actor::SqlValue::text("running"),
                mariner_db::write_actor::SqlValue::integer(0),
            ],
            vec!["id"],
            vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
        )
        .await
        .expect("stamp running");
    worker_pool
        .enqueue(vec![EnrichmentTask::Show {
            show_id: show.id.clone(),
            library_id: lib.id.clone(),
        }])
        .await
        .expect("enqueue show");

    await_enrichment_status(&pool, &lib, "done").await;
    let stored = library::find_by_id(&pool, lib.id.clone())
        .await
        .expect("find");
    assert_eq!(stored.enrichment_status, PipelineStatus::Done);
    assert!(!worker_pool.active(&lib.id));
}

/// `enqueue_show` routes through `pool.enqueue` (accounting invariant), so a lone
/// on-demand show both starts and finalizes a run.
#[tokio::test]
async fn on_demand_show_enqueue_routes_through_pool_and_finalizes() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "on-demand", LibraryType::Tv, "").await;
    let t = test_support::now_secs();
    let show = test_support::insert_tv_show(
        &handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Test Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    let service = enrichment_service(pool.clone(), handle.clone()).await;
    let worker_pool = service.spawn_pool();

    // Simulate the scan having stamped 'running'.
    worker_pool.note_run_started(&lib.id);
    handle
        .update(
            mariner_db::write_actor::WritePriority::Low,
            mariner_db::write_actor::TableName::Libraries,
            vec!["enrichment_status", "enrichment_total"],
            vec![
                mariner_db::write_actor::SqlValue::text("running"),
                mariner_db::write_actor::SqlValue::integer(0),
            ],
            vec!["id"],
            vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
        )
        .await
        .expect("stamp running");
    service
        .enqueue_show(show.id.clone())
        .await
        .expect("enqueue show");

    await_enrichment_status(&pool, &lib, "done").await;
    let stored = library::find_by_id(&pool, lib.id.clone())
        .await
        .expect("find");
    assert_eq!(stored.enrichment_status, PipelineStatus::Done);
}

/// A standalone admin trigger enqueues one `Show` task, starts its own tracked run,
/// and finalizes to `done` once the show and its episodes are processed: episodes
/// ride the show write and progress rides `episodes_written`.
#[tokio::test]
async fn enqueue_show_starts_and_finalizes_a_standalone_run() {
    use std::time::Duration;

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().unwrap();

    let lib = test_support::seed_library(&handle, "enrich-show", LibraryType::Tv, "").await;
    let t = test_support::now_secs();
    let show = test_support::insert_tv_show(
        &handle,
        &tv_show::NewTvShow {
            library_id: lib.id.clone(),
            title: "Full Test Show".to_owned(),
            provider_id: None,
            provider: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert show");
    let season = test_support::insert_tv_season(
        &handle,
        &tv_season::NewTvSeason {
            show_id: show.id.clone(),
            season_number: 1,
            provider_id: None,
            created_at: t,
            updated_at: t,
        },
    )
    .await
    .expect("insert season");

    // A present episode with no metadata row — flagged for enrichment.
    let file_path = dir.path().join("Full Test Show.S01E01.mkv");
    std::fs::write(&file_path, b"episode content").expect("write episode file");
    let meta = std::fs::metadata(&file_path).expect("metadata");
    let episode = media_item::insert(
        &handle,
        &models::NewMediaItem::builder()
            .library_id(lib.id.clone())
            .path(file_path.to_string_lossy().to_string())
            .size(meta.len() as i64)
            .mtime(
                meta.modified()
                    .unwrap()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs() as i64,
            )
            .season_id(Some(season.id.clone()))
            .episode_number(Some(1))
            .album_id(None)
            .track_number(None)
            .created_at(t)
            .updated_at(t)
            .build()
            .unwrap(),
    )
    .await
    .expect("insert episode");

    let service = enrichment_service(pool.clone(), handle.clone()).await;
    let worker_pool = service.spawn_pool();

    // No run is active yet — this must be a standalone admin trigger.
    assert!(
        !worker_pool.active(&lib.id),
        "no scan run should be in flight before enqueue_show"
    );

    let enrichable = media_item::find_enrichable_by_show_id(&pool, show.id.clone())
        .await
        .expect("find_enrichable_by_show_id");
    assert_eq!(enrichable.len(), 1, "one present un-enriched episode");
    assert_eq!(enrichable[0].id, episode.id);

    service
        .enqueue_show(show.id.clone())
        .await
        .expect("enqueue show");
    assert!(
        worker_pool.active(&lib.id),
        "enqueue_show should have started a tracked run"
    );

    // Both the show (poster) and its episode (metadata) must be done.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find")
            .enrichment_status
            == PipelineStatus::Done
        {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            panic!("enrichment run did not finalize");
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let stored = library::find_by_id(&pool, lib.id.clone())
        .await
        .expect("find");
    assert_eq!(stored.enrichment_status, PipelineStatus::Done);
    assert!(!worker_pool.active(&lib.id), "run should be finalized");

    // The Show task enriched both the show and its episode via the guarded write.
    let enriched_show = tv_show::find_by_id(&pool, show.id)
        .await
        .expect("find show");
    assert!(
        enriched_show.poster_url.is_some(),
        "Show task should have written show metadata"
    );
    let ep_metadata = mariner_db::models::media_metadata::find_by_media_item_id(&pool, episode.id)
        .await
        .expect("Show task should have written episode metadata");
    assert!(
        !ep_metadata.needs_review && ep_metadata.provider.as_deref() != Some("fallback"),
        "episode should be successfully enriched (not flagged/fallback)"
    );
}

/// Two concurrent triggers on the same library must not clobber run accounting:
/// the start lock makes one start the run and the other append, and
/// `pending_shows` lets it finalize only after BOTH shows' episodes are enriched.
#[tokio::test]
async fn concurrent_enqueue_show_on_same_library_does_not_clobber_run() {
    use std::time::Duration;

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().unwrap();

    let lib = test_support::seed_library(&handle, "concurrent-enrich", LibraryType::Tv, "").await;

    // A second stub TV record so BOTH shows resolve; an unresolvable show would fail
    // its Show task and leave its episode un-enriched.
    let second_record = ProviderMetadata {
        provider_id: "stub-tv-full-2".into(),
        title: "Second Full Show".into(),
        year: Some(2022),
        media_type: ProviderMediaType::Tv,
        overview: Some("A second full test show.".into()),
        poster_url: Some("https://example.com/posters/tv-full-2.jpg".into()),
        provider: "stub".into(),
        seasons: vec![mariner_providers::types::ProviderSeason {
            season_number: 1,
            name: Some("Season 1".into()),
            episodes: vec![mariner_providers::types::ProviderEpisode {
                season_number: 1,
                episode_number: 1,
                name: Some("Second Pilot".into()),
                provider_id: Some("stub-ep-201".into()),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let stub: Arc<dyn MatchProvider> =
        Arc::new(StubProvider::with_custom_data(vec![second_record]));
    let gateway = Gateway::new().with_match_providers(LibraryType::Tv, vec![stub_provider(), stub]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await;
    let worker_pool = service.spawn_pool();

    async fn seed_show_with_episode(
        handle: &WriteActorHandle,
        dir: &TempDir,
        lib: &models::Library,
        title: &str,
    ) -> (ShowId, ItemId) {
        let t = test_support::now_secs();
        let show = test_support::insert_tv_show(
            handle,
            &tv_show::NewTvShow {
                library_id: lib.id.clone(),
                title: title.to_owned(),
                provider_id: None,
                provider: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert show");
        let season = test_support::insert_tv_season(
            handle,
            &tv_season::NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season");

        // Distinct paths per show — paths must be unique across the library.
        let slug = title.to_lowercase().replace(' ', "_");
        let file_path = dir.path().join(format!("{slug}.S01E01.mkv"));
        std::fs::write(&file_path, b"episode content").expect("write episode file");
        let meta = std::fs::metadata(&file_path).expect("metadata");
        let episode = media_item::insert(
            handle,
            &models::NewMediaItem::builder()
                .library_id(lib.id.clone())
                .path(file_path.to_string_lossy().to_string())
                .size(meta.len() as i64)
                .mtime(
                    meta.modified()
                        .unwrap()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64,
                )
                .season_id(Some(season.id.clone()))
                .episode_number(Some(1))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .unwrap(),
        )
        .await
        .expect("insert episode");
        (show.id, episode.id)
    }

    // Two shows that both match the stub, each with one present un-enriched episode.
    let (show_a, ep_a) = seed_show_with_episode(&handle, &dir, &lib, "Full Test Show").await;
    let (show_b, ep_b) = seed_show_with_episode(&handle, &dir, &lib, "Second Full Show").await;

    let (a, b) = tokio::join!(service.enqueue_show(show_a), service.enqueue_show(show_b),);
    a.expect("enqueue show A");
    b.expect("enqueue show B");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if library::find_by_id(&pool, lib.id.clone())
            .await
            .expect("find")
            .enrichment_status
            == PipelineStatus::Done
        {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            panic!("enrichment run did not finalize");
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let stored = library::find_by_id(&pool, lib.id.clone())
        .await
        .expect("find");
    assert_eq!(stored.enrichment_status, PipelineStatus::Done);
    assert!(!worker_pool.active(&lib.id), "run should be finalized");

    // Both episodes must be enriched — early finalization would leave one bare.
    for ep_id in [ep_a, ep_b] {
        mariner_db::models::media_metadata::find_by_media_item_id(&pool, ep_id)
            .await
            .expect("episode should have been enriched before the run finalized");
    }
}

// ── Bulk/async enrichment ──────────────────────────────────────────────────

use crate::JobId;
use crate::services::{CancelToken, JobContext, JobOrigin, ProgressReporter};

fn bulk_job_context(config: &EnrichmentJobConfig) -> JobContext {
    JobContext {
        origin: JobOrigin::Queued(JobId::new()),
        subject: None,
        config: serde_json::to_value(config).expect("encode job config"),
        now: test_support::now_secs(),
        progress: ProgressReporter::noop(),
        cancel: CancelToken::new(),
    }
}

#[tokio::test]
async fn bulk_filter_job_enriches_a_pending_movie() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;
    let service = enrichment_service(pool.clone(), handle).await;

    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Auto,
        targets: Vec::new(),
        filter: Some(EnrichmentJobFilter {
            kind: Some("movie".to_owned()),
            ..Default::default()
        }),
        dry_run: false,
    };
    let outcome = service
        .run_bulk_job(bulk_job_context(&config))
        .await
        .expect("bulk job runs");
    assert!(outcome.summary.is_some_and(|s| s.contains("1/1")));

    let metadata =
        mariner_db::models::media_metadata::find_optional_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("metadata query")
            .expect("item should be enriched");
    assert_eq!(metadata.title, "Example Title");
}

#[tokio::test]
async fn bulk_apply_job_writes_the_explicit_match() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Something Else (1999).mkv",
    )
    .await;
    let service = enrichment_service(pool.clone(), handle).await;

    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Apply,
        targets: vec![EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: item.id.to_string(),
            provider: Some("stub".to_owned()),
            provider_id: Some("stub-movie-example_title".to_owned()),
        }],
        filter: None,
        dry_run: false,
    };
    service
        .run_bulk_job(bulk_job_context(&config))
        .await
        .expect("apply job runs");

    let metadata =
        mariner_db::models::media_metadata::find_optional_by_media_item_id(&pool, item.id.clone())
            .await
            .expect("metadata query")
            .expect("apply should write metadata");
    assert_eq!(metadata.title, "Example Title");
    assert!(!metadata.needs_review);
}

#[tokio::test]
async fn preview_resolves_the_match_without_writing() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Something Else (1999).mkv",
    )
    .await;
    let service = enrichment_service(pool.clone(), handle).await;

    let rows = service
        .preview_apply(&[EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: item.id.to_string(),
            provider: Some("stub".to_owned()),
            provider_id: Some("stub-movie-example_title".to_owned()),
        }])
        .await
        .expect("preview runs");

    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].title.as_deref(), Some("Example Title"));
    assert!(rows[0].poster_url.is_some());
    assert_eq!(rows[0].error, None);
    assert!(
        mariner_db::models::media_metadata::find_optional_by_media_item_id(&pool, item.id)
            .await
            .expect("metadata query")
            .is_none(),
        "preview must not write"
    );
}

#[tokio::test]
async fn bulk_config_rejects_targets_and_filter_together() {
    let db = test_support::test_db().await;
    let service = enrichment_service(db.pool.clone(), db.handle.clone()).await;
    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Auto,
        targets: vec![EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: ItemId::new().to_string(),
            provider: None,
            provider_id: None,
        }],
        filter: Some(EnrichmentJobFilter::default()),
        dry_run: false,
    };
    let error = service
        .run_bulk_job(bulk_job_context(&config))
        .await
        .expect_err("targets + filter must be rejected");
    assert!(error.to_string().contains("mutually exclusive"));
}

#[tokio::test]
async fn bulk_config_rejects_dry_run_outside_apply() {
    let db = test_support::test_db().await;
    let service = enrichment_service(db.pool.clone(), db.handle.clone()).await;
    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Auto,
        targets: vec![EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: ItemId::new().to_string(),
            provider: None,
            provider_id: None,
        }],
        filter: None,
        dry_run: true,
    };
    let error = service
        .run_bulk_job(bulk_job_context(&config))
        .await
        .expect_err("dry_run outside apply must be rejected");
    assert!(error.to_string().contains("dry_run"));
}

#[tokio::test]
async fn pending_page_lists_items_and_shows_with_filters() {
    let db = test_support::test_db().await;
    let handle = db.handle.clone();
    let movies = test_support::seed_library(&handle, "Movies", LibraryType::Movie, "/movies").await;
    let tv = test_support::seed_library(&handle, "TV", LibraryType::Tv, "/tv").await;
    test_support::seed_media_item(&handle, &movies.id, "/movies/Pending.mkv").await;
    test_support::seed_tv_show(&handle, &tv.id, "Pending Show", None).await;
    let service = enrichment_service(db.pool.clone(), handle).await;

    let all = service
        .pending_page(mariner_db::models::PendingMetadataFilter::default(), 1, 20)
        .await
        .expect("pending page");
    assert_eq!(all.total, 2);
    assert_eq!(all.rows.len(), 2);
    assert_eq!(
        all.rows
            .iter()
            .find(|row| row.is_show())
            .map(|row| row.title.as_str()),
        Some("Pending Show")
    );

    let movie_only = service
        .pending_page(
            mariner_db::models::PendingMetadataFilter {
                kind: Some(mariner_db::models::PendingKind::Movie),
                ..Default::default()
            },
            1,
            25,
        )
        .await
        .expect("movie pending page");
    assert_eq!(movie_only.total, 1);
    assert_eq!(movie_only.rows[0].kind, "item");
}

#[tokio::test]
async fn bulk_config_rejects_more_than_the_target_cap() {
    let db = test_support::test_db().await;
    let service = enrichment_service(db.pool.clone(), db.handle.clone()).await;
    let targets = (0..=MAX_BULK_TARGETS)
        .map(|_| EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: ItemId::new().to_string(),
            provider: None,
            provider_id: None,
        })
        .collect();
    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Auto,
        targets,
        filter: None,
        dry_run: false,
    };
    let error = service
        .run_bulk_job(bulk_job_context(&config))
        .await
        .expect_err("over the cap must be rejected");
    assert!(error.to_string().contains("at most"));
}

#[tokio::test]
async fn queued_bulk_job_enriches_through_the_real_handler() {
    use crate::services::{Job, QueuePolicy};

    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;
    let service = enrichment_service(pool.clone(), handle).await;

    let executor = Job::new(JOB_KIND, "Metadata enrichment")
        .queue(QueuePolicy::new().with_concurrency(1).with_max_attempts(1))
        .on({
            let service = service.clone();
            move |ctx| {
                let service = service.clone();
                async move { service.run_bulk_job(ctx).await }
            }
        })
        .executor();
    let queue = crate::services::ops::jobs::start_test_queue(vec![executor], &db).await;
    let service = service.with_queue(queue);

    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Auto,
        targets: vec![EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: item.id.to_string(),
            provider: None,
            provider_id: None,
        }],
        filter: None,
        dry_run: false,
    };
    let job_id = service
        .enqueue_bulk(config, None)
        .await
        .expect("enqueue bulk job");
    assert!(!job_id.to_string().is_empty());

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if mariner_db::models::media_metadata::find_optional_by_media_item_id(
            &pool,
            item.id.clone(),
        )
        .await
        .expect("metadata query")
        .is_some()
        {
            break;
        }
        if tokio::time::Instant::now() > deadline {
            panic!("queued bulk job did not enrich the item");
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn bulk_job_fails_when_every_target_fails() {
    let db = test_support::test_db().await;
    let service = enrichment_service(db.pool.clone(), db.handle.clone()).await;
    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Apply,
        targets: vec![EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: ItemId::new().to_string(),
            provider: Some("stub".to_owned()),
            provider_id: Some("stub-movie-example_title".to_owned()),
        }],
        filter: None,
        dry_run: false,
    };
    let error = service
        .run_bulk_job(bulk_job_context(&config))
        .await
        .expect_err("an all-failed batch must be a failed job");
    assert!(error.to_string().contains("0/1"));
}

#[tokio::test]
async fn preview_enforces_the_target_bound() {
    let db = test_support::test_db().await;
    let service = enrichment_service(db.pool.clone(), db.handle.clone()).await;
    let target = || EnrichmentJobTarget {
        kind: EnrichmentTargetKind::Item,
        id: ItemId::new().to_string(),
        provider: Some("stub".to_owned()),
        provider_id: Some("stub-movie-example_title".to_owned()),
    };

    let allowed: Vec<_> = (0..MAX_PREVIEW_TARGETS).map(|_| target()).collect();
    let rows = service
        .preview_apply(&allowed)
        .await
        .expect("exactly the cap is allowed");
    assert_eq!(rows.len(), MAX_PREVIEW_TARGETS);

    let too_many: Vec<_> = (0..=MAX_PREVIEW_TARGETS).map(|_| target()).collect();
    let error = service
        .preview_apply(&too_many)
        .await
        .expect_err("one over the cap is rejected");
    assert!(error.to_string().contains("at most"));
}

#[tokio::test]
async fn bulk_job_observes_cancellation_before_work() {
    let db = test_support::test_db().await;
    let service = enrichment_service(db.pool.clone(), db.handle.clone()).await;
    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Auto,
        targets: vec![EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: ItemId::new().to_string(),
            provider: None,
            provider_id: None,
        }],
        filter: None,
        dry_run: false,
    };
    let ctx = bulk_job_context(&config);
    ctx.cancel.cancel();
    let outcome = service
        .run_bulk_job(ctx)
        .await
        .expect("a cancelled job is not a failure");
    let summary = outcome.summary.expect("cancelled job summary");
    assert!(summary.contains("cancelled after 0/1"));
}

#[tokio::test]
async fn bulk_auto_job_preserves_a_verified_metadata_row() {
    // The single-item admin trigger and an explicit-target bulk job both run
    // `auto` mode; neither may turn a verified row into a fallback.
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;
    let seeded = test_support::seed_media_metadata_with(
        &handle,
        &item.id,
        "Verified Title",
        test_support::SeedMediaMetadata {
            provider: Some("stub".to_owned()),
            ..Default::default()
        },
    )
    .await;

    let service = unmatched_movie_service(pool.clone(), handle).await;
    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Auto,
        targets: vec![EnrichmentJobTarget {
            kind: EnrichmentTargetKind::Item,
            id: item.id.to_string(),
            provider: None,
            provider_id: None,
        }],
        filter: None,
        dry_run: false,
    };
    let error = service
        .run_bulk_job(bulk_job_context(&config))
        .await
        .expect_err("an unmatched target must fail the job");

    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("verified metadata row should still exist");
    assert_eq!(meta.id, seeded.id, "verified row identity must survive");
    assert_eq!(meta.title, "Verified Title");
    assert_eq!(meta.provider.as_deref(), Some("stub"));
    assert_eq!(
        meta.updated_at, seeded.updated_at,
        "an untouched row keeps its updated_at"
    );
    assert!(
        error.to_string().contains("verified metadata preserved"),
        "bulk failure must explain the skip, got: {error}"
    );
}

#[tokio::test]
async fn bulk_filter_job_still_updates_a_fallback_metadata_row() {
    // A fallback row is pending, so the server-side-filter bulk path targets it;
    // the guard must not stop that refresh.
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");

    let (_lib, item) = setup_library_with_item(
        &handle,
        LibraryType::Movie,
        &dir,
        "Example Title (2010).mkv",
    )
    .await;
    test_support::seed_media_metadata_with(
        &handle,
        &item.id,
        "Old Fallback",
        test_support::SeedMediaMetadata {
            provider: Some("fallback".to_owned()),
            ..Default::default()
        },
    )
    .await;

    let service = unmatched_movie_service(pool.clone(), handle).await;
    let config = EnrichmentJobConfig {
        mode: EnrichmentMode::Auto,
        targets: Vec::new(),
        filter: Some(EnrichmentJobFilter {
            kind: Some("movie".to_owned()),
            ..Default::default()
        }),
        dry_run: false,
    };
    service
        .run_bulk_job(bulk_job_context(&config))
        .await
        .expect_err("the only pending target cannot match a provider");

    let meta = media_metadata::find_by_media_item_id(&pool, item.id)
        .await
        .expect("fallback row should still exist");
    assert_eq!(meta.title, "Example Title");
    assert_eq!(meta.provider.as_deref(), Some("fallback"));
}

/// Resolve provider that signals when it starts, then waits for release, so a
/// gateway swap can happen while its lookup is in flight.
struct GatedResolveProvider {
    provider: &'static str,
    title: &'static str,
    entered: Arc<tokio::sync::Semaphore>,
    release: Arc<tokio::sync::Semaphore>,
}

#[async_trait::async_trait]
impl MatchProvider for GatedResolveProvider {
    fn name(&self) -> &'static str {
        self.provider
    }

    async fn search(
        &self,
        _query: &str,
        _media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        self.entered.add_permits(1);
        let permit = self
            .release
            .acquire()
            .await
            .map_err(|_| ProviderError::ProviderFailure("release closed".into()))?;
        permit.forget();
        Ok(vec![ProviderSearchResult {
            provider_id: "movie-1".into(),
            title: "Movie".into(),
            year: Some(2021),
            media_type: ProviderMediaType::Movie,
            poster_url: None,
        }])
    }

    async fn fetch_details(&self, provider_id: &str) -> Result<ProviderMetadata, ProviderError> {
        Ok(ProviderMetadata {
            provider_id: provider_id.into(),
            title: self.title.into(),
            year: Some(2021),
            media_type: ProviderMediaType::Movie,
            provider: self.provider.into(),
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn in_flight_resolve_finishes_on_old_gateway_after_swap() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let write_actor = db.handle.clone();
    let dir = TempDir::new().expect("temp dir");
    let (_lib, item) =
        setup_library_with_item(&write_actor, LibraryType::Movie, &dir, "Movie (2021).mkv").await;

    let entered = Arc::new(tokio::sync::Semaphore::new(0));
    let release = Arc::new(tokio::sync::Semaphore::new(0));
    let old_gateway = Gateway::new().with_match_providers(
        LibraryType::Movie,
        vec![Arc::new(GatedResolveProvider {
            provider: "old",
            title: "Old Title",
            entered: entered.clone(),
            release: release.clone(),
        })],
    );
    let handle = GatewayHandle::new(old_gateway);
    let service =
        EnrichmentService::new_for_test(pool.clone(), handle.clone(), EventBus::new(), write_actor)
            .await;

    let task = tokio::spawn({
        let service = service.clone();
        let item_id = item.id.clone();
        async move { service.enrich_item(item_id, None).await }
    });

    let _entered = entered.acquire().await.expect("provider started");
    handle.replace(Gateway::new().with_match_providers(
        LibraryType::Movie,
        vec![Arc::new(GatedResolveProvider {
            provider: "new",
            title: "New Title",
            entered: Arc::new(tokio::sync::Semaphore::new(0)),
            release: Arc::new(tokio::sync::Semaphore::new(1)),
        })],
    ));
    release.add_permits(1);

    task.await
        .expect("join enrich task")
        .expect("in-flight resolve completes on old gateway");
    let meta = media_metadata::find_by_media_item_id(&pool, item.id.clone())
        .await
        .expect("metadata row written");
    assert_eq!(meta.title, "Old Title");
    assert_eq!(
        service.default_provider_for(&LibraryType::Movie).as_deref(),
        Some("new")
    );
}

struct LocalizedProvider;

#[async_trait::async_trait]
impl MatchProvider for LocalizedProvider {
    fn name(&self) -> &'static str {
        "localized"
    }
    async fn search(
        &self,
        _query: &str,
        _media_type: &LibraryType,
    ) -> Result<Vec<ProviderSearchResult>, ProviderError> {
        Ok(vec![ProviderSearchResult {
            provider_id: "localized-1".into(),
            title: "Game of Thrones".into(),
            year: Some(2011),
            media_type: ProviderMediaType::Tv,
            poster_url: None,
        }])
    }
    async fn fetch_details(&self, _id: &str) -> Result<ProviderMetadata, ProviderError> {
        Ok(ProviderMetadata {
            provider_id: "localized-1".into(),
            title: "Game of Thrones".into(),
            year: Some(2011),
            overview: Some("English overview".into()),
            provider: "localized".into(),
            media_type: ProviderMediaType::Movie,
            translations: vec![
                mariner_providers::ProviderTranslation {
                    language: "ar".into(),
                    field: "title".into(),
                    value: "صراع العروش".into(),
                },
                mariner_providers::ProviderTranslation {
                    language: "ar".into(),
                    field: "overview".into(),
                    value: "نظرة عامة".into(),
                },
                mariner_providers::ProviderTranslation {
                    language: "fr".into(),
                    field: "title".into(),
                    value: "Le Trône de fer".into(),
                },
            ],
            alternate_titles: vec![mariner_providers::ProviderAlternateTitle {
                language: Some("ar".into()),
                title: "صراع العروش".into(),
            }],
            ..Default::default()
        })
    }
}

#[tokio::test]
async fn enrich_item_persists_all_supported_translations_and_searchable_aliases() {
    let db = test_support::test_db().await;
    let dir = TempDir::new().expect("temp dir");
    let (lib, item) =
        setup_library_with_item(&db.handle, LibraryType::Movie, &dir, "Game of Thrones.mkv").await;
    let gateway =
        Gateway::new().with_match_providers(LibraryType::Movie, vec![Arc::new(LocalizedProvider)]);
    let service = EnrichmentService::new_for_test(
        db.pool.clone(),
        gateway,
        EventBus::new(),
        db.handle.clone(),
    )
    .await;
    service
        .enrich_item_full(item.id.clone())
        .await
        .expect("enrich item");

    let translations = mariner_db::models::metadata_translation::find_for_entity(
        &db.pool,
        "movie",
        &item.id.to_string(),
    )
    .await
    .expect("translations");
    assert_eq!(
        mariner_db::models::metadata_translation::localized_value(&translations, "title", "ar"),
        Some("صراع العروش")
    );
    assert_eq!(
        mariner_db::models::metadata_translation::localized_value(&translations, "title", "fr"),
        Some("Le Trône de fer")
    );
    assert_eq!(
        mariner_db::models::metadata_translation::localized_value(&translations, "title", "de"),
        None,
        "callers fall back to the base/English title when no translation exists"
    );
    let alts = mariner_db::models::alternate_title::find_for_entity(
        &db.pool,
        "movie",
        &item.id.to_string(),
    )
    .await
    .expect("aliases");
    assert!(alts.iter().any(|a| a.title == "صراع العروش"));

    let matches = media_item::search_matches(&db.pool, "صراع العروش", None, None, None, 0, 10)
        .await
        .expect("search by Arabic alias");
    assert!(
        matches
            .iter()
            .any(|m| matches!(m, media_item::SearchMatch::Item(id) if id == &item.id))
    );

    let meta = mariner_db::models::metadata_override::effective_metadata_batch(
        &db.pool,
        std::slice::from_ref(&item.id),
    )
    .await
    .expect("effective");
    let title_map = meta[&item.id]
        .translations
        .get("title")
        .expect("title translations");
    assert_eq!(
        mariner_db::models::metadata_translation::localized_value(
            &meta[&item.id].translations,
            "title",
            "ar",
        ),
        Some("صراع العروش")
    );
    assert!(title_map.contains_key("ar"));
    let _ = lib;
}

#[tokio::test]
async fn enrich_show_full_updates_title_and_persists_translations_without_changing_identity() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "TV", LibraryType::Tv, "").await;
    let show = test_support::seed_tv_show(&db.handle, &lib.id, "Game of Thrones", None).await;
    let metadata = ProviderMetadata {
        provider_id: "localized-show".into(),
        title: "Game of Thrones".into(),
        year: Some(2011),
        provider: "localized".into(),
        media_type: ProviderMediaType::Tv,
        translations: vec![mariner_providers::ProviderTranslation {
            language: "ar".into(),
            field: "title".into(),
            value: "صراع العروش".into(),
        }],
        alternate_titles: vec![mariner_providers::ProviderAlternateTitle {
            language: Some("ar".into()),
            title: "صراع العروش".into(),
        }],
        ..Default::default()
    };
    db.handle
        .enrich_show_full(show.id.clone(), lib.id.clone(), metadata, false)
        .await
        .expect("enrich show full");

    let updated = mariner_db::models::tv_show::find_by_id(&db.pool, show.id.clone())
        .await
        .expect("show");
    assert_eq!(updated.title, "Game of Thrones");
    // Filename identity still resolves by the original parsed title.
    let by_old = mariner_db::models::tv_show::find_by_title_and_library(
        &db.pool,
        "Game of Thrones",
        lib.id.clone(),
    )
    .await
    .expect("lookup")
    .expect("show found by identity key");
    assert_eq!(by_old.id, show.id);

    let translations = mariner_db::models::metadata_translation::find_for_entity(
        &db.pool,
        "show",
        &show.id.to_string(),
    )
    .await
    .expect("translations");
    assert_eq!(
        mariner_db::models::metadata_translation::localized_value(&translations, "title", "ar"),
        Some("صراع العروش")
    );
    let alts = mariner_db::models::alternate_title::find_for_entity(
        &db.pool,
        "show",
        &show.id.to_string(),
    )
    .await
    .expect("aliases");
    assert!(alts.iter().any(|a| a.title == "صراع العروش"));
}

#[tokio::test]
async fn refresh_with_empty_or_other_provider_translations_preserves_stored_rows() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let dir = TempDir::new().expect("temp dir");
    let item = setup_library_with_item(&db.handle, LibraryType::Movie, &dir, "Example.mkv")
        .await
        .1;

    async fn enrich_once(
        handle: &mariner_db::write_actor::WriteActorHandle,
        item_id: crate::ItemId,
        library_id: crate::LibraryId,
        provider: &str,
        translations: Vec<mariner_providers::ProviderTranslation>,
    ) {
        let (tx, rx) = tokio::sync::oneshot::channel();
        handle
            .send_low(WriteCommand::EnrichItemFull {
                item_id,
                library_id,
                metadata: ProviderMetadata {
                    provider_id: "p1".into(),
                    title: "Example".into(),
                    provider: provider.into(),
                    media_type: ProviderMediaType::Movie,
                    translations,
                    ..Default::default()
                },
                library_type: LibraryType::Movie,
                needs_review: false,
                refresh: false,
                reply: tx,
            })
            .await
            .expect("send");
        rx.await.expect("recv").expect("enrich");
    }

    enrich_once(
        &db.handle,
        item.id.clone(),
        lib.id.clone(),
        "tmdb",
        vec![mariner_providers::ProviderTranslation {
            language: "ar".into(),
            field: "title".into(),
            value: "مثال".into(),
        }],
    )
    .await;
    enrich_once(
        &db.handle,
        item.id.clone(),
        lib.id.clone(),
        "tvdb",
        vec![mariner_providers::ProviderTranslation {
            language: "fr".into(),
            field: "title".into(),
            value: "Exemple".into(),
        }],
    )
    .await;
    // Empty follow-up from the same provider must not wipe anything.
    enrich_once(&db.handle, item.id.clone(), lib.id.clone(), "tvdb", vec![]).await;

    let translations = mariner_db::models::metadata_translation::find_for_entity(
        &db.pool,
        "movie",
        &item.id.to_string(),
    )
    .await
    .expect("translations");
    assert_eq!(
        mariner_db::models::metadata_translation::localized_value(&translations, "title", "ar"),
        Some("مثال")
    );
    assert_eq!(
        mariner_db::models::metadata_translation::localized_value(&translations, "title", "fr"),
        Some("Exemple")
    );
}

#[tokio::test]
async fn original_title_outside_supported_languages_is_kept_with_its_own_language_tag() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let dir = TempDir::new().expect("temp dir");
    let item = setup_library_with_item(&db.handle, LibraryType::Movie, &dir, "Attack.mkv")
        .await
        .1;
    let (tx, rx) = tokio::sync::oneshot::channel();
    db.handle
        .send_low(WriteCommand::EnrichItemFull {
            item_id: item.id.clone(),
            library_id: lib.id.clone(),
            metadata: ProviderMetadata {
                provider_id: "p1".into(),
                title: "Attack on Titan".into(),
                provider: "tmdb".into(),
                media_type: ProviderMediaType::Movie,
                title_language: Some("en".into()),
                original_language: Some("ja".into()),
                original_title: Some("進撃の巨人".into()),
                ..Default::default()
            },
            library_type: LibraryType::Movie,
            needs_review: false,
            refresh: false,
            reply: tx,
        })
        .await
        .expect("send");
    rx.await.expect("recv").expect("enrich");

    let alts = mariner_db::models::alternate_title::find_for_entity(
        &db.pool,
        "movie",
        &item.id.to_string(),
    )
    .await
    .expect("aliases");
    assert!(
        alts.iter()
            .any(|a| a.title == "Attack on Titan" && a.language == "en")
    );
    assert!(
        alts.iter()
            .any(|a| a.title == "進撃の巨人" && a.language == "ja")
    );
    let normalized_titles = mariner_db::models::alternate_title::find_normalized_for_entity(
        &db.pool,
        "movie",
        &item.id.to_string(),
    )
    .await
    .expect("normalized aliases");
    assert!(
        !normalized_titles.iter().any(|title| title == "no"),
        "a mixed-script title must not persist a lossy kana-only romanization: {normalized_titles:?}"
    );
    assert!(
        !normalized_titles
            .iter()
            .any(|title| title == "attack on titan 進撃の巨人"),
        "the full original title is kept as its own alias only"
    );
}

#[tokio::test]
async fn classic_music_enrichment_skips_translation_persistence_without_check_abort() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Music", LibraryType::Music, "").await;
    let dir = TempDir::new().expect("temp dir");
    let (_, item) =
        setup_library_with_item(&db.handle, LibraryType::Music, &dir, "Track.flac").await;
    let (tx, rx) = tokio::sync::oneshot::channel();
    db.handle
        .send_low(WriteCommand::EnrichItem {
            item_id: item.id.clone(),
            library_id: lib.id,
            metadata: ProviderMetadata {
                provider_id: "m1".into(),
                title: "Track".into(),
                provider: "itunes".into(),
                media_type: ProviderMediaType::Music,
                translations: vec![mariner_providers::ProviderTranslation {
                    language: "ar".into(),
                    field: "title".into(),
                    value: "مقطع".into(),
                }],
                ..Default::default()
            },
            parsed: ParsedFilename {
                title: "Track".into(),
                year: None,
                season: None,
                episodes: vec![],
                album_hint: None,
                artist_hint: None,
                track_number: None,
            },
            library_type: LibraryType::Music,
            needs_review: false,
            reply: tx,
        })
        .await
        .expect("send");
    rx.await
        .expect("recv")
        .expect("music enrich must not pass an invalid translation entity type");
}

#[tokio::test]
async fn enrich_persists_display_only_person_name_translations() {
    let db = test_support::test_db().await;
    let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
    let dir = TempDir::new().expect("temp dir");
    let item = setup_library_with_item(&db.handle, LibraryType::Movie, &dir, "Actor Film.mkv")
        .await
        .1;
    let (tx, rx) = tokio::sync::oneshot::channel();
    db.handle
        .send_low(WriteCommand::EnrichItemFull {
            item_id: item.id.clone(),
            library_id: lib.id.clone(),
            metadata: ProviderMetadata {
                provider_id: "p1".into(),
                title: "Actor Film".into(),
                provider: "tmdb".into(),
                media_type: ProviderMediaType::Movie,
                cast: vec![ProviderCastMember {
                    provider_id: Some("42".into()),
                    name: "Salloum Haddad".into(),
                    character: Some("Lead".into()),
                    order: Some(0),
                    image_url: None,
                    remote_ids: vec![],
                    translations: vec![mariner_providers::ProviderTranslation {
                        language: "ar".into(),
                        field: "name".into(),
                        value: "سلوم حداد".into(),
                    }],
                }],
                ..Default::default()
            },
            library_type: LibraryType::Movie,
            needs_review: false,
            refresh: false,
            reply: tx,
        })
        .await
        .expect("send");
    rx.await.expect("recv").expect("enrich");

    let person = mariner_db::models::person::find_by_name(&db.pool, "Salloum Haddad")
        .await
        .expect("find person")
        .expect("person exists");
    let translations = mariner_db::models::person_translation::find_for_persons(
        &db.pool,
        &[person.id.to_string()],
    )
    .await
    .expect("person translations");
    assert_eq!(
        mariner_db::models::metadata_translation::localized_value(
            &translations[&person.id.to_string()],
            "name",
            "ar",
        ),
        Some("سلوم حداد")
    );
}

#[tokio::test]
async fn worker_pool_cancel_run_skips_queued_tasks_and_finalizes_cancelled() {
    let db = test_support::test_db().await;
    let pool = db.pool.clone();
    let handle = db.handle.clone();
    let lib = test_support::seed_library(&handle, "cancel-pool", LibraryType::Movie, "").await;

    let gateway = Gateway::new()
        .with_match_providers(LibraryType::Movie, vec![stub_provider()])
        .with_match_providers(LibraryType::Tv, vec![stub_provider(), stub_provider()])
        .with_match_providers(LibraryType::Music, vec![stub_provider()]);
    let service =
        EnrichmentService::new_for_test(pool.clone(), gateway, EventBus::new(), handle.clone())
            .await
            .with_max_concurrent(2);
    let worker_pool = service.spawn_pool();

    worker_pool.note_run_started(&lib.id);
    handle
        .update(
            mariner_db::write_actor::WritePriority::Low,
            mariner_db::write_actor::TableName::Libraries,
            vec!["enrichment_status", "enrichment_total"],
            vec![
                mariner_db::write_actor::SqlValue::text("running"),
                mariner_db::write_actor::SqlValue::integer(2),
            ],
            vec!["id"],
            vec![mariner_db::write_actor::SqlValue::text(lib.id.as_str())],
        )
        .await
        .expect("stamp running");

    worker_pool.cancel_run(&lib.id);
    let tasks: Vec<EnrichmentTask> = (0..2)
        .map(|_| EnrichmentTask::Item {
            item_id: mariner_db::ItemId::new(),
            library_id: lib.id.clone(),
            path: "/never/executed.mkv".to_owned(),
            mtime: 0,
            generation: 0,
        })
        .collect();
    worker_pool.enqueue(tasks).await.expect("enqueue");

    await_enrichment_status(&pool, &lib, "cancelled").await;
    let stored = library::find_by_id(&pool, lib.id.clone())
        .await
        .expect("find");
    assert_eq!(stored.enrichment_done, 0, "skipped tasks did not run");
    assert_eq!(stored.enrichment_total, 2);
    assert!(!worker_pool.active(&lib.id));
}
