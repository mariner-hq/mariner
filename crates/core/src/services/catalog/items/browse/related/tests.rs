use super::*;
use crate::parental::ContentRestriction;
use crate::services::browse::LibraryItem;
use crate::test_support::{TestDb, seed_library, seed_media_item, test_db};
use crate::{LibraryId, LibraryType, UserId, WriteCommand};
use mariner_providers::{ProviderCastMember, ProviderGenre, ProviderMetadata};

struct Catalog {
    db: TestDb,
    library_id: LibraryId,
    viewer: Viewer,
}

impl Catalog {
    async fn new() -> Self {
        let db = test_db().await;
        let library = seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        Self {
            db,
            library_id: library.id,
            viewer: Viewer::admin(UserId::new()),
        }
    }

    async fn add(&self, movie: ProviderMetadata) -> ItemId {
        let path = format!("/movies/{}.mkv", movie.title);
        let item = seed_media_item(&self.db.handle, &self.library_id, &path).await;
        self.write(&item.id, movie, false).await;
        item.id
    }

    async fn write(&self, id: &ItemId, movie: ProviderMetadata, refresh: bool) {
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
        assert_eq!(result.await.unwrap().unwrap().items_written, 1);
    }

    async fn rail(&self, id: &ItemId) -> Vec<String> {
        let result = BrowseService::new(self.db.pool.clone())
            .related_movies(id, &self.viewer)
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
    c.viewer = Viewer::standard(
        UserId::new(),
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
