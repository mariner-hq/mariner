//! Series affinity uses episode memberships, but every limit and score applies
//! to distinct shows. All reads share the caller's SQLite snapshot.
use super::{TitleAccess, TitleSignals, related::push_current_access, repo::push_visibility_show};
use crate::{
    ShowId,
    models::{ModelError, TvShow},
};
use sqlx::{QueryBuilder, Sqlite, SqliteConnection};

fn visible(access: &TitleAccess<'_>) -> QueryBuilder<Sqlite> {
    let mut b = QueryBuilder::new(
        "WITH visible AS NOT MATERIALIZED (
         SELECT ts.* FROM tv_shows ts JOIN libraries l ON ts.library_id=l.id
         WHERE l.type='tv' AND EXISTS (
           SELECT 1 FROM tv_seasons s JOIN media_items m ON m.season_id=s.id
           WHERE s.show_id=ts.id AND m.library_id=ts.library_id AND m.missing_since IS NULL)",
    );
    push_visibility_show(&mut b, access.allowed, access.restriction);
    push_current_access(&mut b, access, "ts.library_id");
    b.push(")");
    b
}

// Collapse recurring roles and repeated genre tags before applying the same
// signal limits as films. Only direct series matches are attributable to
// the current provider snapshot; the historical registry can outlive it.
const SIGNALS: &str = "
 SELECT v.id, v.provider, v.provider_id, NULL AS franchise_id, v.year,
        v.original_language, v.original_country,
        (SELECT json_group_array(genre_id) FROM (
            SELECT DISTINCT g.genre_id FROM tv_seasons s
            JOIN media_items m ON m.season_id=s.id
            JOIN media_item_genres g ON g.media_item_id=m.id
            WHERE s.show_id=v.id AND m.missing_since IS NULL AND m.library_id=v.library_id
            ORDER BY g.genre_id LIMIT 16
        )) AS genres,
        (SELECT json_group_array(json_array(person_id, billed)) FROM (
            SELECT a.person_id, MIN(a.billing_order) AS billed FROM tv_seasons s
            JOIN media_items m ON m.season_id=s.id
            JOIN media_item_cast a ON a.media_item_id=m.id
            WHERE s.show_id=v.id AND m.missing_since IS NULL AND m.library_id=v.library_id
              AND a.billing_order BETWEEN 0 AND 4
            GROUP BY a.person_id ORDER BY billed, a.person_id LIMIT 5
        )) AS leads,
        '{}' AS aliases
 FROM visible v";

pub async fn related_shows(
    conn: &mut SqliteConnection,
    source: &ShowId,
    access: &TitleAccess<'_>,
) -> Result<(TitleSignals<ShowId>, Vec<TitleSignals<ShowId>>), ModelError> {
    let seed = visible(access)
        .push(SIGNALS)
        .push(" WHERE v.id=")
        .push_bind(source.clone())
        .build_query_as::<TitleSignals<ShowId>>()
        .fetch_optional(&mut *conn)
        .await?
        .ok_or_else(|| ModelError::TvShowNotFound(source.to_string()))?;
    if seed.leads.is_empty() && seed.genres.is_empty() {
        return Ok((seed, Vec::new()));
    }
    let mut b = visible(access);
    b.push(
        ", episodes AS NOT MATERIALIZED (
        SELECT m.id, s.show_id, m.library_id FROM media_items m JOIN tv_seasons s ON s.id=m.season_id
        WHERE m.missing_since IS NULL AND s.show_id<>",
    )
    .push_bind(source.clone())
    .push("), hits(id) AS (SELECT NULL WHERE 0");
    // Group indexed memberships before checking grants and ratings. The
    // number of episodes never consumes a quota or boosts a match.
    if !seed.leads.is_empty() {
        b.push(
            " UNION ALL SELECT * FROM (SELECT v.id FROM (
            SELECT e.show_id,e.library_id,MIN(a.billing_order) AS billed,
                   COUNT(DISTINCT a.person_id) AS shared
            FROM media_item_cast a CROSS JOIN episodes e ON e.id=a.media_item_id
            WHERE a.billing_order BETWEEN 0 AND 4 AND a.person_id IN (",
        );
        let mut list = b.separated(",");
        for (person, _) in &seed.leads {
            list.push_bind(person.clone());
        }
        b.push(
            ") GROUP BY e.show_id,e.library_id) h
            JOIN visible v ON v.id=h.show_id AND v.library_id=h.library_id
            ORDER BY h.billed,h.shared DESC,v.id LIMIT 320)",
        );
    }
    if !seed.genres.is_empty() {
        b.push(
            " UNION ALL SELECT * FROM (SELECT v.id FROM (
            SELECT e.show_id,e.library_id,COUNT(DISTINCT g.genre_id) AS shared
            FROM media_item_genres g CROSS JOIN episodes e ON e.id=g.media_item_id
            WHERE g.genre_id IN (",
        );
        let mut list = b.separated(",");
        for genre in &seed.genres {
            list.push_bind(genre.clone());
        }
        b.push(
            ") GROUP BY e.show_id,e.library_id) h
            JOIN visible v ON v.id=h.show_id AND v.library_id=h.library_id
            ORDER BY ",
        );
        if let Some(country) = seed
            .original_country
            .as_deref()
            .map(str::trim)
            .filter(|c| c.len() == 2)
        {
            b.push("(trim(v.original_country)=")
                .push_bind(country.to_owned())
                .push(" COLLATE NOCASE) DESC,");
        }
        if let Some(language) = seed
            .original_language
            .as_deref()
            .and_then(mariner_types::normalize_language)
        {
            b.push("(lower(substr(trim(v.original_language),1,instr(replace(trim(v.original_language),'_','-') || '-', '-') - 1)) IN (");
            let mut list = b.separated(",");
            for alias in mariner_types::language_aliases(&language) {
                list.push_bind(alias.to_owned());
            }
            b.push(")) DESC,");
        }
        b.push(" h.shared DESC,v.id LIMIT 768)");
    }
    let candidates = b
        .push(")")
        .push(SIGNALS)
        .push(" WHERE v.id IN (SELECT id FROM hits)")
        .build_query_as()
        .fetch_all(conn)
        .await?;
    Ok((seed, candidates))
}

pub async fn visible_show_cards(
    conn: &mut SqliteConnection,
    ranked: &[ShowId],
    access: &TitleAccess<'_>,
) -> Result<Vec<TvShow>, ModelError> {
    if ranked.is_empty() {
        return Ok(Vec::new());
    }
    let mut b = visible(access);
    b.push(" SELECT * FROM visible WHERE id IN (");
    let mut list = b.separated(",");
    for id in ranked {
        list.push_bind(id.clone());
    }
    let mut cards = b
        .push(")")
        .build_query_as::<TvShow>()
        .fetch_all(conn)
        .await?;
    cards.sort_by_key(|card| ranked.iter().position(|id| id == &card.id));
    Ok(cards)
}
