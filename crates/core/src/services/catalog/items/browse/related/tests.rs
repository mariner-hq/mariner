use super::*;
use crate::parental::ContentRestriction;
use crate::services::browse::LibraryItem;
use crate::test_support::{TestDb, seed_library, seed_media_item, seed_user, test_db};
use crate::{LibraryId, LibraryType, WriteCommand};
use mariner_db::models::{metadata_override, profile, user_library};
use mariner_providers::{ProviderCastMember, ProviderGenre, ProviderMetadata, ProviderRemoteId};

struct Catalog {
    db: TestDb,
    library_id: LibraryId,
    viewer: Viewer,
}

impl Catalog {
    async fn new() -> Self {
        let db = test_db().await;
        let library = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let admin = seed_user(&db.handle, "admin", true).await;
        Self {
            db,
            library_id: library.id,
            viewer: Viewer::admin(admin.id),
        }
    }

    async fn add(&self, movie: ProviderMetadata) -> ItemId {
        let path = format!("/movies/{}.mkv", movie.title);
        let item = seed_media_item(&self.db.handle, &self.library_id, &path).await;
        self.write(&item.id, movie, false).await;
        item.id
    }

    async fn write(&self, id: &ItemId, movie: ProviderMetadata, refresh: bool) {
        assert_eq!(self.apply(id, movie, refresh).await, 1);
    }

    async fn apply(&self, id: &ItemId, movie: ProviderMetadata, refresh: bool) -> u64 {
        let (reply, result) = tokio::sync::oneshot::channel();
        self.db
            .handle
            .send_low(WriteCommand::EnrichItemFull {
                item_id: id.clone(),
                library_id: self.library_id.clone(),
                metadata: movie,
                library_type: LibraryType::Movie,
                needs_review: false,
                refresh,
                reply,
            })
            .await
            .unwrap();
        result.await.unwrap().unwrap().items_written
    }

    async fn rail(&self, id: &ItemId) -> Vec<String> {
        let result = BrowseService::new(self.db.pool.clone())
            .related_movies(id, &self.viewer, None)
            .await
            .unwrap();
        assert_eq!(result.items.len() as i64, result.total);
        result
            .items
            .into_iter()
            .map(|entry| {
                let LibraryItem::Movie(item) = entry else {
                    panic!("non-movie")
                };
                item.metadata.unwrap().title
            })
            .collect()
    }
}

#[tokio::test]
async fn related_movies_recheck_winners_and_source_in_the_card_snapshot() {
    let c = Catalog::new().await;
    let child = seed_user(&c.db.handle, "viewer", false).await;
    let second = seed_library(&c.db.handle, "Second", LibraryType::Movie, "").await;
    let grants = vec![c.library_id.clone(), second.id.clone()];
    user_library::set_libraries(&c.db.handle, child.id.clone(), &grants)
        .await
        .unwrap();
    let viewer = Viewer::standard(
        child.id.clone(),
        Some(ContentRestriction::from_max_rating("PG")),
        grants,
    );
    let movie = |title| {
        let mut m = film(title, 2001, ("US", "en"), &[], Some("9"), None);
        m.content_rating = Some("PG".into());
        m
    };
    let id = c.add(movie("Source")).await;
    let rated = c.add(movie("Rated")).await;
    let moved = seed_media_item(&c.db.handle, &second.id, "/movies/second.mkv").await;
    c.write(&moved.id, movie("Granted"), false).await;
    let service = BrowseService::new(c.db.pool.clone());
    let (seed, candidates) = related_movies(
        &c.db.pool,
        &id,
        viewer.allowed_libraries(),
        viewer.restriction(),
    )
    .await
    .unwrap();
    let ranked = rank(&seed, &candidates);
    assert_eq!(ranked.len(), 2);
    let read = || service.related_movies(&id, &viewer, None);
    assert_eq!(read().await.unwrap().total, 2);

    // Interleave commits after selection, before loading actual metadata.
    let mut restricted = movie("New restricted title");
    restricted.content_rating = Some("R".into());
    c.write(&rated, restricted.clone(), true).await;
    let page = read().await.unwrap();
    assert_eq!(page.total, 1);
    assert!(matches!(&page.items[..], [LibraryItem::Movie(card)] if card.item.id == moved.id));
    user_library::revoke(&c.db.handle, child.id.clone(), second.id)
        .await
        .unwrap();
    let page = read().await.unwrap();
    assert_eq!(page.total, 0);
    assert!(page.items.is_empty());
    c.write(&id, restricted, true).await;
    assert!(matches!(
        read().await,
        Err(ServiceError::Repository(ModelError::MediaItemNotFound(_)))
    ));
    c.write(&id, movie("Restored"), true).await;
    user_library::revoke(&c.db.handle, child.id.clone(), c.library_id.clone())
        .await
        .unwrap();
    assert!(read().await.is_err());
    user_library::grant(&c.db.handle, child.id.clone(), c.library_id.clone())
        .await
        .unwrap();
    assert!(read().await.is_ok());
    let old = profile::find_by_user_id(&c.db.pool, child.id)
        .await
        .unwrap();
    profile::update_admin(
        &c.db.pool,
        &c.db.handle,
        old.id,
        &profile::UpdateAdminProfile {
            display_name: old.display_name,
            kind: old.kind,
            avatar_key: old.avatar_key,
            max_content_rating: Some("G".into()),
        },
    )
    .await
    .unwrap();
    assert!(read().await.is_err());
}

fn chapter(title: &str, key: &str, imdb: &str) -> ProviderMetadata {
    let mut movie = film(title, 2000, ("US", "en"), &[], Some("12"), None);
    movie.provider_id = format!("tmdb-movie-{key}");
    movie.remote_ids = vec![ProviderRemoteId {
        source: "IMDb".into(),
        id: imdb.into(),
    }];
    movie
}

#[tokio::test]
async fn related_movies_exclude_transitive_editions_of_the_source() {
    let c = Catalog::new().await;
    let mut source = chapter("Source", "1", "tt1");
    source.remote_ids.clear();
    let id = c.add(source).await;
    c.add(chapter("Other edition", "2", "tt1")).await;
    c.add(chapter("Bridge", "1", "tt1")).await;
    c.add(chapter("Sequel", "3", "tt3")).await;
    assert_eq!(c.rail(&id).await, ["Sequel"]);
}

#[tokio::test]
async fn related_movies_deduplicate_only_current_direct_and_remote_evidence() {
    let c = Catalog::new().await;
    let corrected = c.add(chapter("Incorrect", "1", "tt1")).await;
    c.write(&corrected, chapter("Second", "2", "tt2"), true)
        .await;
    let first = c.add(chapter("First", "1", "tt1")).await;
    assert_eq!(c.rail(&first).await, ["Second"]);
    assert_eq!(c.rail(&corrected).await, ["First"]);
    // The registry can have only one owner per remote key. Another
    // provider's edition still reports the same current IMDb bridge.
    let mut alternate = chapter("Alternate", "9", "tt2");
    alternate.provider = "tvdb".into();
    alternate.provider_id = "tvdb-movie-9".into();
    alternate.franchise_id = None;
    alternate.genres = film("", 2000, ("US", "en"), &["Action"], None, None).genres;
    let alt = c.add(alternate).await;
    let mut partial = chapter("Second", "2", "tt2");
    partial.remote_ids.clear();
    partial.genres = film("", 2000, ("US", "en"), &["Action"], None, None).genres;
    c.write(&corrected, partial, true).await;
    assert_eq!(c.rail(&corrected).await, ["First"]);
    assert!(c.rail(&alt).await.is_empty());
    c.write(&corrected, chapter("Skipped automatic", "1", "tt1"), false)
        .await;
    assert_eq!(c.rail(&first).await, ["Second"]);
    c.db.handle.delete_item(corrected).await.unwrap();
    assert!(c.rail(&first).await.is_empty());
}

#[tokio::test]
async fn related_movies_protect_nfo_and_replace_unverified_evidence_automatically() {
    let c = Catalog::new().await;
    let mut pending = chapter("Pending", "1", "tt1");
    pending.needs_review = true;
    let id = c.add(pending).await;
    c.write(&id, chapter("Updated", "2", "tt2"), false).await;
    let first = c.add(chapter("First", "1", "tt1")).await;
    assert_eq!(c.rail(&first).await, ["Updated"]);
    let mut nfo = chapter("Local", "3", "tt3");
    nfo.provider = "nfo".into();
    nfo.franchise_id = None;
    let local = c.add(nfo).await;
    assert_eq!(
        c.apply(&local, chapter("Ignored", "4", "tt4"), true).await,
        0
    );
    assert!(c.rail(&local).await.is_empty());
}

#[tokio::test]
async fn related_movies_keep_aliases_in_a_saturated_language_lane() {
    let c = Catalog::new().await;
    let make =
        |name: &str, language: &str| film(name, 2001, ("", language), &["Drama"], None, None);
    let id = c.add(make("Seed", "es-MX")).await;
    c.add(make("Older", "spa")).await;
    // At exactly 64 newer hits, the independent regional lookup must run.
    for i in 0..64 {
        c.add(make(&format!("Other {i}"), "English")).await;
    }
    assert_eq!(c.rail(&id).await, ["Older"]);
}

#[tokio::test]
async fn related_movies_consider_the_second_shared_lead_when_genres_are_missing() {
    let c = Catalog::new().await;
    let movie = |name, rank| {
        let mut m = film(name, 2001, ("", ""), &[], None, Some(("1", "First")));
        m.cast[0].order = Some(rank);
        m.cast.push(ProviderCastMember {
            name: "Second".into(),
            provider_id: Some("2".into()),
            order: Some(1),
            character: None,
            image_url: None,
            remote_ids: vec![],
            translations: vec![],
        });
        m
    };
    let id = c.add(movie("Source", 0)).await;
    c.add(movie("Other", 4)).await;
    assert_eq!(c.rail(&id).await, ["Other"]);
}

#[tokio::test]
async fn related_movies_recover_regional_matches_when_both_genres_are_saturated() {
    let c = Catalog::new().await;
    let genres = ["Action", "Drama"];
    let seed = c
        .add(film("Seed", 2007, ("EG", "ar"), &genres, None, None))
        .await;
    c.add(film("Older local", 1999, ("EG", "ar"), &genres, None, None))
        .await;
    for genre in genres {
        for i in 0..96 {
            c.add(film(
                &format!("{genre}-{i}"),
                2010,
                ("US", "en"),
                &[genre],
                None,
                None,
            ))
            .await;
        }
    }
    assert_eq!(c.rail(&seed).await, ["Older local"]);
}

#[tokio::test]
async fn related_movies_select_effective_franchise_year_before_cutoff() {
    let c = Catalog::new().await;
    let movie = |title: &str, year| {
        let mut m = film(title, 2000, ("US", "en"), &[], Some("5"), None);
        m.year = year;
        m
    };
    let seed = c.add(movie("Seed", Some(2000))).await;
    for i in 0..64 {
        c.add(movie(&format!("Unknown {i}"), None)).await;
    }
    c.add(movie("Dated", Some(2002))).await;
    let edited = c.add(movie("Edited", Some(2030))).await;
    metadata_override::apply_override(
        &c.db.handle,
        &c.db.pool,
        &metadata_override::ApplyOverride {
            media_item_id: edited,
            field_name: "year".into(),
            override_value: "2001".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(&c.rail(&seed).await[..2], ["Edited", "Dated"]);
}

// Synthetic provider ids; names and localized spellings are display-only.
fn film(
    title: &str,
    year: i64,
    origin: (&str, &str),
    genres: &[&str],
    franchise: Option<&str>,
    lead: Option<(&str, &str)>,
) -> ProviderMetadata {
    ProviderMetadata {
        title: title.into(),
        year: Some(year),
        provider: "tmdb".into(),
        provider_id: ItemId::new().to_string(),
        original_country: Some(origin.0.into()),
        original_language: Some(origin.1.into()),
        franchise_id: franchise.map(str::to_owned),
        genres: genres
            .iter()
            .map(|name| ProviderGenre {
                name: (*name).into(),
                provider_id: None,
                remote_ids: vec![],
                canonical_key: None,
            })
            .collect(),
        cast: lead
            .into_iter()
            .map(|(key, name)| ProviderCastMember {
                name: name.into(),
                provider_id: Some(key.into()),
                character: None,
                order: Some(0),
                remote_ids: vec![],
                translations: vec![],
                image_url: None,
            })
            .collect(),
        ..Default::default()
    }
}

#[tokio::test]
async fn related_movies_order_franchises_then_leads_then_local_genre_matches() {
    let c = Catalog::new().await;
    let us = ("US", "en");
    let eg = ("EG", "ar");
    let keanu = Some(("1", "Keanu Reeves"));
    let sakka = Some(("2", "Ahmed El Sakka"));
    let action = &["Action"];
    let wick = c
        .add(film(
            "John Wick",
            2014,
            us,
            &["Thriller", "Action"],
            Some("10"),
            keanu,
        ))
        .await;
    c.add(film("Chapter 4", 2023, us, action, Some("10"), keanu))
        .await;
    c.add(film("Chapter 2", 2017, us, &[], Some("10"), None))
        .await;
    c.add(film("Chapter 3", 2019, us, action, Some("10"), keanu))
        .await;
    c.add(film(
        "The Matrix",
        1999,
        us,
        &["Science Fiction", "Action"],
        None,
        keanu,
    ))
    .await;
    c.add(film("Die Hard", 1988, ("us", "eng"), action, None, None))
        .await;
    c.add(film("Heat", 1995, us, &["Action", "Thriller"], None, None))
        .await;
    let island = c
        .add(film(
            "Al Jazeera",
            2007,
            eg,
            &["Drama", "Action"],
            Some("11"),
            sakka,
        ))
        .await;
    c.add(film("Al Jazeera 2", 2014, eg, action, Some("11"), sakka))
        .await;
    c.add(film(
        "Tito",
        2004,
        ("EG", "ara"),
        action,
        None,
        Some(("2", "أحمد السقا")),
    ))
    .await;
    c.add(film("The Passage", 2019, eg, action, None, None))
        .await;
    c.add(film(
        "500 Days of Summer",
        2009,
        us,
        &["Comedy", "Drama", "Romance"],
        None,
        None,
    ))
    .await;
    let expected = [
        "Chapter 2",
        "Chapter 3",
        "Chapter 4",
        "The Matrix",
        "Heat",
        "Die Hard",
    ];
    assert_eq!(c.rail(&wick).await, expected);
    assert_eq!(
        c.rail(&island).await,
        ["Al Jazeera 2", "Tito", "The Passage"]
    );
    assert_eq!(c.rail(&wick).await, expected);
}

#[tokio::test]
async fn related_movies_ignore_collisions_duplicates_and_clear_changed_membership() {
    let c = Catalog::new().await;
    let lead = Some(("7", "Same Name"));
    let unknown = ("", "");
    let source = film("Source", 2000, unknown, &[], Some("12"), lead);
    let mut copy = source.clone();
    copy.title = "Another edition".into();
    let id = c.add(source).await;
    c.add(copy).await;
    let mut foreign = film("Other provider", 2001, unknown, &[], Some("12"), lead);
    foreign.provider = "tvdb".into();
    c.add(foreign).await;
    c.add(film(
        "Namesake",
        2002,
        unknown,
        &[],
        None,
        Some(("8", "Same Name")),
    ))
    .await;
    let sequel = c
        .add(film("Sequel", 2003, unknown, &[], Some("12"), None))
        .await;
    c.add(film("Older match", 1990, unknown, &[], None, lead))
        .await;
    let mut cameo = film("Cameo", 1991, unknown, &[], None, lead);
    cameo.cast[0].order = Some(25);
    c.add(cameo).await;
    assert_eq!(c.rail(&id).await, ["Sequel", "Older match"]);
    c.write(
        &sequel,
        film("Replacement", 1995, unknown, &[], None, None),
        true,
    )
    .await;
    assert!(c.rail(&sequel).await.is_empty());
    assert_eq!(c.rail(&id).await, ["Older match"]);
}

#[tokio::test]
async fn related_movies_cap_ties_and_prefer_matching_original_language() {
    let c = Catalog::new().await;
    let genres = &["Action", "Adventure"];
    let id = c
        .add(film("Seed", 2020, ("EG", "ar"), genres, None, None))
        .await;
    c.add(film(
        "Different language",
        2020,
        ("EG", "en"),
        genres,
        None,
        None,
    ))
    .await;
    let mut expected = Vec::new();
    for i in 0..22 {
        let title = format!("Film {}", 22 - i);
        let key = c
            .add(film(&title, 2020, ("EG", "ara"), genres, None, None))
            .await;
        expected.push((key, title));
    }
    expected.sort();
    let titles: Vec<_> = expected
        .into_iter()
        .take(20)
        .map(|(_, title)| title)
        .collect();
    assert_eq!(c.rail(&id).await, titles);
}

#[tokio::test]
async fn related_movies_preserve_independent_signals_when_a_genre_window_is_exhausted() {
    let mut c = Catalog::new().await;
    let child = seed_user(&c.db.handle, "child", false).await;
    user_library::grant(&c.db.handle, child.id.clone(), c.library_id.clone())
        .await
        .unwrap();
    c.viewer = Viewer::standard(
        child.id,
        Some(ContentRestriction::from_max_rating("PG")),
        vec![c.library_id.clone()],
    );
    let eg = ("EG", "ar");
    let lead = Some(("23", "Ahmed El Sakka"));
    let seed = c
        .add(film(
            "Source",
            2007,
            eg,
            &["Action", "Crime"],
            Some("9"),
            lead,
        ))
        .await;

    // Both high-confidence matches will be outside the common genre window.
    c.add(film("Sequel", 2014, eg, &["Action"], Some("9"), None))
        .await;
    c.add(film("Lead", 2004, eg, &["Action"], None, lead)).await;
    let mut restricted = film("Restricted sequel", 2010, eg, &["Crime"], Some("9"), lead);
    restricted.content_rating = Some("R".into());
    c.add(restricted).await;

    // A second genre still supplies regional matches. Each pair differs on
    // only one origin axis; the bilingual match has the least favorable year.
    for (name, year, origin) in [
        ("Both", 1970, ("eg", "ara")),
        ("Country", 2007, ("EG", "fr")),
        ("Language", 2007, ("LB", "ar")),
    ] {
        c.add(film(name, year, origin, &["Crime"], None, None))
            .await;
    }

    for i in 0..120 {
        let origin = match i % 3 {
            0 => eg,
            1 => ("US", "en"),
            _ => ("", ""),
        };
        let mut movie = film(&format!("Other {i}"), 2007, origin, &["Action"], None, None);
        if origin == eg {
            movie.content_rating = Some("R".into());
        }
        c.add(movie).await;
    }
    assert_eq!(
        c.rail(&seed).await,
        ["Sequel", "Lead", "Both", "Country", "Language"]
    );
}
