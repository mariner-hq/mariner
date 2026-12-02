//! MediaItem repository — search.

use super::*;

/// Caps that bound the SQL/CPU a single search request can drive. Input is
/// free-form user text; without these a very long token would build a
/// many-thousand-term `MATCH`/`instr` statement and an unbounded rerank.
const MAX_FTS_TOKENS: usize = 16;
const MAX_FUZZY_BIGRAMS: usize = 12;
const MAX_FUZZY_CANDIDATES: i64 = 2_000;
/// Below this length a token carries too little signal to correct.
const MIN_FUZZY_TOKEN_CHARS: usize = 3;
/// Cap on tokens probed per request — bounds the candidate queries on a miss.
const MAX_FUZZY_TOKENS: usize = 6;
/// Function words are never treated as typos; correcting them only adds noise.
const FUZZY_STOPWORDS: &[&str] = &[
    "the", "and", "of", "a", "an", "to", "in", "on", "for", "is", "it", "or", "as", "at", "by",
    "with", "from",
];

/// Build a safe FTS5 `MATCH` string from free user input.
///
/// Input is split on non-alphanumeric boundaries so no FTS operator or quote
/// in the query can reach the parser; every token is quoted, and the final
/// token gets a `*` prefix so as-you-type matches partial words. Returns `None`
/// for input with no usable tokens (the caller treats that as "no results").
pub fn fts_query(input: &str) -> Option<String> {
    let mut tokens: Vec<String> = input
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .take(MAX_FTS_TOKENS)
        .map(str::to_lowercase)
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let last = tokens.len() - 1;
    let parts: Vec<String> = tokens
        .drain(..)
        .enumerate()
        .map(|(index, token)| {
            let escaped = token.replace('"', "\"\"");
            if index == last {
                format!("\"{escaped}\"*")
            } else {
                format!("\"{escaped}\"")
            }
        })
        .collect();
    Some(parts.join(" "))
}

/// The distinct character bigrams of a token (lowercased alphanumerics).
fn bigrams(token: &str) -> Vec<String> {
    let chars: Vec<char> = token.chars().flat_map(char::to_lowercase).collect();
    chars.windows(2).map(|pair| pair.iter().collect()).collect()
}

/// Damerau-Levenshtein (optimal string alignment) edit distance, in characters —
/// a transposition counts as one edit, so `aavtra`/`avatar` is distance 2.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().flat_map(char::to_lowercase).collect();
    let b: Vec<char> = b.chars().flat_map(char::to_lowercase).collect();
    let mut d = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = (d[i - 1][j] + 1)
                .min(d[i][j - 1] + 1)
                .min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d[i][j] = d[i][j].min(d[i - 2][j - 2] + cost);
            }
        }
    }
    d[a.len()][b.len()]
}

/// The alphanumeric runs of a query with their byte spans. The spans let a
/// correction replace exactly one token and leave the rest of the phrase —
/// including punctuation such as `can't` — untouched.
fn token_spans(query: &str) -> Vec<(usize, usize, &str)> {
    let mut spans = Vec::new();
    let mut start = None;
    for (index, ch) in query.char_indices() {
        if ch.is_alphanumeric() {
            start.get_or_insert(index);
        } else if let Some(begin) = start.take() {
            spans.push((begin, index, &query[begin..index]));
        }
    }
    if let Some(begin) = start {
        spans.push((begin, query.len(), &query[begin..]));
    }
    spans
}

/// The closest vocabulary term to one token: length-bounded candidates sharing
/// a bigram, reranked by edit distance. `None` when the token is itself a
/// vocabulary term (a real word, not a typo) or nothing is close enough.
async fn correction_for_token(
    pool: &SqlitePool,
    token: &str,
) -> Result<Option<(usize, String)>, ModelError> {
    let length = token.chars().count();
    let grams: Vec<String> = bigrams(token).into_iter().take(MAX_FUZZY_BIGRAMS).collect();
    if grams.is_empty() {
        return Ok(None);
    }

    // Candidates: same-ish length and sharing at least one bigram. This keeps
    // the vocabulary scan small and rejects most terms before the Rust rerank.
    let mut builder =
        QueryBuilder::<Sqlite>::new("SELECT term FROM search_vocab WHERE length(term) BETWEEN ");
    builder.push_bind((length as i64 - 2).max(1));
    builder.push(" AND ");
    builder.push_bind(length as i64 + 2);
    builder.push(" AND (");
    for (index, gram) in grams.iter().enumerate() {
        if index > 0 {
            builder.push(" OR ");
        }
        builder.push("instr(term, ");
        builder.push_bind(gram.clone());
        builder.push(") > 0");
    }
    builder.push(") LIMIT ");
    builder.push_bind(MAX_FUZZY_CANDIDATES);

    let terms: Vec<(String,)> = builder
        .build_query_as()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    // A token that is itself a vocabulary term is a real word — never a typo.
    // (Real-word mistakes like "night" for "knight" are context problems this
    // fallback deliberately does not attempt.)
    if terms.iter().any(|(term,)| term.as_str() == token) {
        return Ok(None);
    }

    // Short words tolerate one edit; long words up to three, never more.
    let max_distance = (length / 3).clamp(1, 3);
    let owned = token.to_owned();
    let best = tokio::task::spawn_blocking(move || {
        terms
            .into_iter()
            .map(|(term,)| (edit_distance(&owned, &term), term))
            .filter(|(distance, term)| *distance > 0 && *distance <= max_distance && *term != owned)
            .min_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)))
    })
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(best)
}

/// A "did you mean" correction for a query that matched nothing.
///
/// The query is split into alphanumeric runs; each token long enough to carry
/// signal (and not a stopword) is offered the closest vocabulary term, and the
/// **longest** such token is rewritten in place — the rest of the phrase is
/// preserved, so `can't copkmlain` becomes `can't complain`. Preferring the
/// longest unknown token keeps the correction on the content word rather than
/// a short function word that merely resembles a different word. `None` when
/// no token is close enough.
pub async fn fuzzy_suggest(pool: &SqlitePool, query: &str) -> Result<Option<String>, ModelError> {
    let mut best: Option<(usize, usize, usize, usize, String)> = None;

    for (start, end, raw) in token_spans(query).into_iter().take(MAX_FUZZY_TOKENS) {
        let token = raw.to_lowercase();
        let length = token.chars().count();
        if length < MIN_FUZZY_TOKEN_CHARS || FUZZY_STOPWORDS.contains(&token.as_str()) {
            continue;
        }
        let Some((distance, term)) = correction_for_token(pool, &token).await? else {
            continue;
        };
        let better = match best {
            None => true,
            Some((best_length, best_distance, _, _, _)) => {
                length > best_length || (length == best_length && distance < best_distance)
            }
        };
        if better {
            best = Some((length, distance, start, end, term));
        }
    }

    let Some((_, _, start, end, term)) = best else {
        return Ok(None);
    };
    let mut corrected = String::with_capacity(query.len() + term.len());
    corrected.push_str(&query[..start]);
    corrected.push_str(&term);
    corrected.push_str(&query[end..]);
    Ok(Some(corrected))
}

/// Matches the effective metadata title (not the raw filename) **or** any
/// cast/crew member whose name contains the query. Episodes are excluded —
/// TV search results surface as shows (see [`search_matches`]). The
/// items-only branch spec mirror; production search uses the FTS5 engine
/// ([`search_matches`]).
/// `restriction` optionally filters by content rating. `allowed` restricts to
/// the viewer's granted libraries — `None` (admins) is unrestricted.
///
/// Items-only legacy path: production search runs the union in
/// [`search_matches`] (items + shows); this fn is kept as the items-branch
/// spec mirror, covered by its unit tests only.
// Used by this crate's tests only.
#[cfg_attr(not(test), allow(dead_code))]
pub async fn search_by_title(
    pool: &SqlitePool,
    params: &SearchByTitle<'_>,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<Vec<MediaItem>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id, mi.library_id, mi.path, mi.size, mi.mtime, \
                    mi.missing_since, mi.season_id, mi.episode_number, \
                    mi.album_id, mi.track_number, \
                    mi.created_at, mi.updated_at \
             FROM media_items mi \
             JOIN media_metadata mm ON mm.media_item_id = mi.id \
             JOIN libraries l ON l.id = mi.library_id \
             WHERE mi.season_id IS NULL AND (mm.title LIKE '%' || ",
    );
    builder.push_bind(params.query);
    builder.push(
        " || '%' OR EXISTS (SELECT 1 FROM media_item_cast mic \
              JOIN people p ON p.id = mic.person_id \
              WHERE mic.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(params.query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM media_item_crew micr \
              JOIN people p ON p.id = micr.person_id \
              WHERE micr.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(params.query);
    builder.push(" || '%')) AND (");
    builder.push_bind(params.media_type);
    builder.push(" IS NULL OR l.type = ");
    builder.push_bind(params.media_type);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    push_metadata_present_item(&mut builder);
    builder.push(" ORDER BY mm.title LIMIT ");
    builder.push_bind(params.limit);
    builder.push(" OFFSET ");
    builder.push_bind(params.offset);

    builder
        .build_query_as::<MediaItem>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Count non-episode media items matching a title or person-name search,
/// optionally filtered by library type. `allowed` restricts to the viewer's
/// granted libraries.
pub async fn count_search_by_title(
    pool: &SqlitePool,
    query: &str,
    media_type: Option<&str>,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
) -> Result<i64, ModelError> {
    let Some(match_query) = fts_query(query) else {
        return Ok(0);
    };
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(*) FROM (SELECT mi.id AS id \
             FROM media_items mi \
             JOIN media_metadata mm ON mm.media_item_id = mi.id \
             JOIN libraries l ON l.id = mi.library_id \
             WHERE mi.season_id IS NULL AND (mi.id IN \
                 (SELECT entity_id FROM search_index WHERE entity_type = 'item' AND search_index MATCH ",
    );
    builder.push_bind(match_query);
    builder.push(
        ") OR EXISTS (SELECT 1 FROM media_item_cast mic \
              JOIN people p ON p.id = mic.person_id \
              WHERE mic.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM media_item_crew micr \
              JOIN people p ON p.id = micr.person_id \
              WHERE micr.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(" || '%')) AND (");
    builder.push_bind(media_type);
    builder.push(" IS NULL OR l.type = ");
    builder.push_bind(media_type);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    push_metadata_present_item(&mut builder);
    builder.push(")");

    let row: (i64,) = builder
        .build_query_as()
        .fetch_one(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(row.0)
}

/// Run a union query and decode its rows into typed matches.
pub async fn fetch_matches(
    pool: &SqlitePool,
    mut builder: QueryBuilder<Sqlite>,
) -> Result<Vec<SearchMatch>, ModelError> {
    let rows = builder
        .build_query_as::<UnionRow>()
        .fetch_all(pool)
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rows.into_iter().map(SearchMatch::try_from).collect()
}

/// One page of search matches across non-episode media items and TV shows,
/// ordered by title — the unified search results list.
///
/// Episodes are never returned directly: a TV hit surfaces as its show (the
/// show matches when its own title, or any episode's title/cast/crew, matches
/// the query). The `type` filter applies to each branch (`movie`/`music` →
/// items, `tv` → shows, omitted → both). `restriction` filters each branch on
/// its own rating column (`mm.content_rating` for items, `ts.content_rating`
/// for shows).
///
/// The items branch's WHERE must stay identical to [`count_search_by_title`]
/// and the shows branch's to `tv_show::count_search_shows` — the totals they
/// return drive this list's pagination. `allowed` restricts to the viewer's
/// granted libraries — `None` (admins) is unrestricted.
pub async fn search_matches(
    pool: &SqlitePool,
    query: &str,
    media_type: Option<&str>,
    restriction: Option<&ContentRestriction>,
    allowed: Option<&[LibraryId]>,
    offset: i64,
    limit: i64,
) -> Result<Vec<SearchMatch>, ModelError> {
    let Some(match_query) = fts_query(query) else {
        return Ok(Vec::new());
    };
    // bm25 column weights: title 8, overview 2 — a title hit outranks an
    // overview hit. The UNINDEXED payload columns keep the default 1.0 and
    // contribute nothing. A stable id tiebreak follows the rank.
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT * FROM (WITH item_fts AS \
             (SELECT entity_id, bm25(search_index, 8.0, 2.0) AS rank FROM search_index \
              WHERE entity_type = 'item' AND search_index MATCH ",
    );
    builder.push_bind(match_query.clone());
    builder.push(
        "), show_fts AS \
             (SELECT entity_id, bm25(search_index, 8.0, 2.0) AS rank FROM search_index \
              WHERE entity_type = 'show' AND search_index MATCH ",
    );
    builder.push_bind(match_query);
    builder.push(
        ") \
         SELECT 'item' AS result_kind, mi.id AS result_id, mm.title AS sort_title, item_fts.rank AS rank \
         FROM media_items mi \
         JOIN media_metadata mm ON mm.media_item_id = mi.id \
         JOIN libraries l ON l.id = mi.library_id \
         LEFT JOIN item_fts ON item_fts.entity_id = mi.id \
         WHERE mi.season_id IS NULL AND (item_fts.entity_id IS NOT NULL OR EXISTS (SELECT 1 FROM media_item_cast mic \
              JOIN people p ON p.id = mic.person_id \
              WHERE mic.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM media_item_crew micr \
              JOIN people p ON p.id = micr.person_id \
              WHERE micr.media_item_id = mi.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(" || '%')) AND (");
    builder.push_bind(media_type);
    builder.push(" IS NULL OR l.type = ");
    builder.push_bind(media_type);
    builder.push(")");
    push_library_filter(&mut builder, allowed, "mi");
    push_content_rating_filter(&mut builder, restriction);
    push_metadata_present_item(&mut builder);
    builder.push(
        " UNION ALL \
         SELECT 'show' AS result_kind, ts.id AS result_id, ts.title AS sort_title, show_fts.rank AS rank \
         FROM tv_shows ts \
         LEFT JOIN show_fts ON show_fts.entity_id = ts.id \
         WHERE (show_fts.entity_id IS NOT NULL OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_metadata mm ON mm.media_item_id = mi.id \
              WHERE tvs.show_id = ts.id AND mm.title LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_cast mic ON mic.media_item_id = mi.id \
              JOIN people p ON p.id = mic.person_id \
              WHERE tvs.show_id = ts.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(
        " || '%') OR EXISTS (SELECT 1 FROM tv_seasons tvs \
              JOIN media_items mi ON mi.season_id = tvs.id \
              JOIN media_item_crew micr ON micr.media_item_id = mi.id \
              JOIN people p ON p.id = micr.person_id \
              WHERE tvs.show_id = ts.id AND p.name LIKE '%' || ",
    );
    builder.push_bind(query);
    builder.push(" || '%')) AND (");
    builder.push_bind(media_type);
    builder.push(" IS NULL OR ");
    builder.push_bind(media_type);
    builder.push(" = 'tv')");
    push_show_library_filter(&mut builder, allowed);
    push_content_rating_filter_on(&mut builder, restriction, "ts.content_rating");
    push_metadata_present_show(&mut builder);
    builder.push(") ORDER BY rank IS NULL, rank, sort_title, result_kind, result_id LIMIT ");
    builder.push_bind(limit);
    builder.push(" OFFSET ");
    builder.push_bind(offset);

    fetch_matches(pool, builder).await
}

/// The raw `result_kind`/`result_id` row shape every union query selects,
/// decoded in [`fetch_matches`] into the typed [`SearchMatch`].
#[derive(sqlx::FromRow)]
struct UnionRow {
    result_kind: ResultKind,
    result_id: String,
}

impl TryFrom<UnionRow> for SearchMatch {
    type Error = ModelError;

    fn try_from(row: UnionRow) -> Result<Self, Self::Error> {
        match row.result_kind {
            ResultKind::Item => Ok(SearchMatch::Item(ItemId::parse_str(&row.result_id)?)),
            ResultKind::Show => Ok(SearchMatch::Show(ShowId::parse_str(&row.result_id)?)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{edit_distance, fts_query};

    #[test]
    fn prefixes_the_last_token_and_quotes_every_token() {
        assert_eq!(fts_query("incept"), Some("\"incept\"*".to_owned()));
        assert_eq!(
            fts_query("the dark knight"),
            Some("\"the\" \"dark\" \"knight\"*".to_owned())
        );
    }

    #[test]
    fn neutralizes_fts_operators_and_quotes() {
        // FTS syntax characters never reach the parser: they are split out or
        // escaped, so a query can never be a syntax error or an injection.
        assert_eq!(
            fts_query("a\"b AND c"),
            Some("\"a\" \"b\" \"and\" \"c\"*".to_owned())
        );
        assert_eq!(fts_query("***"), None);
        assert_eq!(fts_query("   "), None);
    }

    #[test]
    fn edit_distance_counts_a_transposition_as_one() {
        assert_eq!(edit_distance("aavtra", "avatar"), 2);
        assert_eq!(edit_distance("avatar", "avatar"), 0);
        assert_eq!(edit_distance("incept", "example_title"), 3);
        assert_eq!(edit_distance("av", "avatar"), 4);
    }

    // ---- Property tests: untrusted search text ----

    use proptest::prelude::*;
    use proptest::test_runner::{Config, RngAlgorithm, TestRng, TestRunner};

    /// Run one property with a fixed seed and a CI-sized case count.
    fn assert_property<S: Strategy>(
        strategy: S,
        check: impl Fn(S::Value) -> Result<(), TestCaseError>,
    ) {
        let config = Config {
            cases: 128,
            ..Config::default()
        };
        let rng = TestRng::deterministic_rng(RngAlgorithm::ChaCha);
        let mut runner = TestRunner::new_with_rng(config, rng);
        runner
            .run(&strategy, check)
            .expect("property must hold for every generated search query");
    }

    /// A `MATCH` string is canonical when it is nothing but space-separated
    /// double-quoted tokens, with at most the final token carrying the prefix
    /// `*`. No unquoted FTS operator or stray quote can survive that form, so
    /// the generated query can never reach the FTS5 parser as syntax.
    fn assert_canonical_match(query: &str) {
        let parts: Vec<&str> = query.split(' ').collect();
        assert!(!parts.is_empty(), "a match string is never empty");
        assert!(parts.len() <= super::MAX_FTS_TOKENS);
        for (index, part) in parts.iter().enumerate() {
            let (token, prefixed) = match part.strip_suffix('*') {
                Some(token) => (token, true),
                None => (*part, false),
            };
            assert!(
                prefixed == (index + 1 == parts.len()),
                "only the final token may be prefix-matched: {query:?}"
            );
            assert!(
                token.len() >= 2 && token.starts_with('"') && token.ends_with('"'),
                "every token is fully quoted: {query:?}"
            );
            let inner = &token[1..token.len() - 1];
            assert!(
                !inner.contains('"') && !inner.contains(char::is_whitespace),
                "a quoted token never contains a quote or whitespace: {query:?}"
            );
        }
    }

    fn arbitrary_search_text() -> impl Strategy<Value = String> {
        prop_oneof![
            4 => proptest::collection::vec(any::<char>(), 0..80).prop_map(String::from_iter),
            1 => proptest::sample::select(vec![
                String::new(),
                "   ".to_owned(),
                "\"".to_owned(),
                "***".to_owned(),
                "-".to_owned(),
                "NEAR(a b)".to_owned(),
                "a\"b AND c".to_owned(),
                "foo* -bar +baz ^qux".to_owned(),
                "col:value NEAR/3 (x OR y)".to_owned(),
                "\u{0}\u{1}\u{301}".to_owned(),
                "😀 \"quoted\"".to_owned(),
            ]),
        ]
    }

    /// Arbitrary user text never panics and either yields a canonical, fully
    /// quoted `MATCH` string or a clean `None` rejection.
    #[test]
    fn arbitrary_search_text_yields_a_canonical_match_or_none() {
        assert_property(arbitrary_search_text(), |input| {
            if let Some(query) = fts_query(&input) {
                assert_canonical_match(&query);
            }
            Ok(())
        });
    }

    /// The builder's output is its own canonical form: feeding it back through
    /// the builder returns the identical string. Restricted to ASCII because
    /// lowercasing some Unicode code points (e.g. `İ` → `i̇`) introduces a
    /// combining mark that the tokenizer would split on a second pass — the
    /// safety property above still covers those inputs.
    #[test]
    fn ascii_match_strings_are_idempotent() {
        let ascii = proptest::collection::vec(0u8..128, 0..80)
            .prop_map(|bytes| bytes.into_iter().map(char::from).collect::<String>());
        assert_property(ascii, |input| {
            if let Some(query) = fts_query(&input) {
                prop_assert_eq!(fts_query(&query), Some(query));
            }
            Ok(())
        });
    }

    #[tokio::test]
    async fn fuzzy_suggest_corrects_a_typo_in_the_vocabulary() {
        use crate::models::library::LibraryType;
        use crate::models::media_metadata::NewMediaMetadata;
        use crate::test_support;

        let db = test_support::test_db().await;
        let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id)
                .title("Example Title".to_owned())
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("metadata"),
        )
        .await
        .expect("insert metadata");

        assert_eq!(
            super::fuzzy_suggest(&db.pool, "aavtra")
                .await
                .expect("suggest")
                .as_deref(),
            Some("avatar")
        );
        // Tokens too short to carry signal are never corrected, and a phrase
        // with no token close to the vocabulary yields nothing.
        assert!(
            super::fuzzy_suggest(&db.pool, "two words")
                .await
                .expect("suggest")
                .is_none()
        );
        assert!(
            super::fuzzy_suggest(&db.pool, "av")
                .await
                .expect("suggest")
                .is_none()
        );
    }

    #[tokio::test]
    async fn fuzzy_suggest_corrects_one_token_in_a_phrase() {
        use crate::models::library::LibraryType;
        use crate::models::media_metadata::NewMediaMetadata;
        use crate::test_support;

        let db = test_support::test_db().await;
        let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item(&db.handle, &lib.id, "/movies/example_title.mkv").await;
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id)
                .title("Example Title".to_owned())
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("metadata"),
        )
        .await
        .expect("insert metadata");

        assert_eq!(
            super::fuzzy_suggest(&db.pool, "can't copkmlain")
                .await
                .expect("suggest")
                .as_deref(),
            Some("can't complain"),
            "the typo token is rewritten in place; the phrase is preserved"
        );
    }

    #[tokio::test]
    async fn search_indexes_effective_overridden_titles() {
        use crate::models::library::LibraryType;
        use crate::models::media_metadata::NewMediaMetadata;
        use crate::test_support;

        let db = test_support::test_db().await;
        let lib = test_support::seed_library(&db.handle, "Movies", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item(&db.handle, &lib.id, "/movies/title.mkv").await;
        let t = test_support::now_secs();
        test_support::insert_media_metadata(
            &db.handle,
            &NewMediaMetadata::builder()
                .media_item_id(item.id.clone())
                .title("Provider Title".to_owned())
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("metadata"),
        )
        .await
        .expect("insert metadata");

        let matches = |query: &'static str| {
            let pool = db.pool.clone();
            async move {
                crate::models::media_item::search_matches(&pool, query, None, None, None, 0, 10)
                    .await
                    .expect("search")
                    .len()
            }
        };

        assert_eq!(matches("custom").await, 0, "override term not indexed yet");

        test_support::seed_metadata_override(&db.handle, &item.id, "title", "Custom Override")
            .await;

        assert_eq!(matches("custom").await, 1, "overridden title is searchable");
    }
}
