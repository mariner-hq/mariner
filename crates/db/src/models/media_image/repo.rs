use super::model::{CachedImageRow, MediaImage};
use crate::models::error::ModelError;
use crate::util;
use crate::write_actor::{SqlValue, TableName, WriteActorHandle, WritePriority};
use crate::{ImageId, ItemId, PersonId, SeasonId, ShowId};
use sqlx::SqlitePool;

/// Images attached to a media item; the art picker lists every variant.
pub async fn find_by_item_id(
    pool: &SqlitePool,
    media_item_id: ItemId,
) -> Result<Vec<MediaImage>, ModelError> {
    sqlx::query_as!(
        MediaImage,
        "SELECT id AS \"id!: ImageId\", kind AS \"kind!: String\", \
                provider AS \"provider!: String\", url AS \"url!: String\", \
                width AS \"width?: i64\", height AS \"height?: i64\", \
                language AS \"language?: String\", score AS \"score?: f64\", \
                sort AS \"sort?: i64\", content_type AS \"content_type?: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM media_item_images \
         WHERE media_item_id = ?1 ORDER BY sort, created_at, id",
        media_item_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Images attached to a show; the art picker lists every variant.
#[allow(dead_code)]
pub async fn find_by_show_id(
    pool: &SqlitePool,
    show_id: ShowId,
) -> Result<Vec<MediaImage>, ModelError> {
    sqlx::query_as!(
        MediaImage,
        "SELECT id AS \"id!: ImageId\", kind AS \"kind!: String\", \
                provider AS \"provider!: String\", url AS \"url!: String\", \
                width AS \"width?: i64\", height AS \"height?: i64\", \
                language AS \"language?: String\", score AS \"score?: f64\", \
                sort AS \"sort?: i64\", content_type AS \"content_type?: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM tv_show_images \
         WHERE show_id = ?1 ORDER BY sort, created_at, id",
        show_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Images attached to a season; the art picker lists every variant.
#[allow(dead_code)]
pub async fn find_by_season_id(
    pool: &SqlitePool,
    season_id: SeasonId,
) -> Result<Vec<MediaImage>, ModelError> {
    sqlx::query_as!(
        MediaImage,
        "SELECT id AS \"id!: ImageId\", kind AS \"kind!: String\", \
                provider AS \"provider!: String\", url AS \"url!: String\", \
                width AS \"width?: i64\", height AS \"height?: i64\", \
                language AS \"language?: String\", score AS \"score?: f64\", \
                sort AS \"sort?: i64\", content_type AS \"content_type?: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM tv_season_images \
         WHERE season_id = ?1 ORDER BY sort, created_at, id",
        season_id
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The best (highest score, then highest resolution) image of a kind for a
/// media item — the cache route's origin-URL source.
pub async fn find_best_item_kind(
    pool: &SqlitePool,
    media_item_id: ItemId,
    kind: &str,
) -> Result<Option<MediaImage>, ModelError> {
    sqlx::query_as!(
        MediaImage,
        "SELECT id AS \"id!: ImageId\", kind AS \"kind!: String\", \
                provider AS \"provider!: String\", url AS \"url!: String\", \
                width AS \"width?: i64\", height AS \"height?: i64\", \
                language AS \"language?: String\", score AS \"score?: f64\", \
                sort AS \"sort?: i64\", content_type AS \"content_type?: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM media_item_images \
         WHERE media_item_id = ?1 AND kind = ?2 \
         ORDER BY score IS NULL, score DESC, width IS NULL, width DESC, sort, created_at \
         LIMIT 1",
        media_item_id,
        kind
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The column referencing the artwork's subject (item/show/season/person) in
/// each artwork table; all four share one row shape.
fn subject_column(table: TableName) -> Option<&'static str> {
    match table {
        TableName::MediaItemImages => Some("media_item_id"),
        TableName::TvShowImages => Some("show_id"),
        TableName::TvSeasonImages => Some("season_id"),
        TableName::PeopleImages => Some("person_id"),
        _ => None,
    }
}

/// Create an artwork row on first serve for a subject whose artwork exists only
/// in its stored URL columns (`poster_url` / `backdrop_url`), so it caches like
/// any provider row. Provider `stored` + score 0 keep the row below a real
/// provider row that arrives later, and `UNIQUE(subject, kind, url)` makes
/// concurrent first-serves idempotent.
pub async fn materialize_stored_artwork(
    wa: &WriteActorHandle,
    table: TableName,
    subject_id: &str,
    kind: &str,
    url: &str,
) -> Result<ImageId, ModelError> {
    let Some(subject_column) = subject_column(table) else {
        return Err(ModelError::DatabaseError(
            "artwork table has no subject column".to_owned(),
        ));
    };
    let id = ImageId::new();
    let now = util::now_secs()?;
    wa.upsert(
        WritePriority::Low,
        table,
        vec![
            "id",
            subject_column,
            "kind",
            "provider",
            "url",
            "score",
            "sort",
            "created_at",
            "updated_at",
        ],
        vec![
            SqlValue::text(id.to_string()),
            SqlValue::text(subject_id.to_owned()),
            SqlValue::text(kind.to_owned()),
            SqlValue::text("stored"),
            SqlValue::text(url.to_owned()),
            SqlValue::real(0.0),
            SqlValue::integer(0),
            SqlValue::integer(now),
            SqlValue::integer(now),
        ],
        vec![subject_column, "kind", "url"],
        vec!["score", "updated_at"],
    )
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(id)
}

/// The best image of a kind for a show — the cache route's origin-URL source.
pub async fn find_best_show_kind(
    pool: &SqlitePool,
    show_id: ShowId,
    kind: &str,
) -> Result<Option<MediaImage>, ModelError> {
    sqlx::query_as!(
        MediaImage,
        "SELECT id AS \"id!: ImageId\", kind AS \"kind!: String\", \
                provider AS \"provider!: String\", url AS \"url!: String\", \
                width AS \"width?: i64\", height AS \"height?: i64\", \
                language AS \"language?: String\", score AS \"score?: f64\", \
                sort AS \"sort?: i64\", content_type AS \"content_type?: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM tv_show_images \
         WHERE show_id = ?1 AND kind = ?2 \
         ORDER BY score IS NULL, score DESC, width IS NULL, width DESC, sort, created_at \
         LIMIT 1",
        show_id,
        kind
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The best image of a kind for a season — the cache route's origin-URL source.
pub async fn find_best_season_kind(
    pool: &SqlitePool,
    season_id: SeasonId,
    kind: &str,
) -> Result<Option<MediaImage>, ModelError> {
    sqlx::query_as!(
        MediaImage,
        "SELECT id AS \"id!: ImageId\", kind AS \"kind!: String\", \
                provider AS \"provider!: String\", url AS \"url!: String\", \
                width AS \"width?: i64\", height AS \"height?: i64\", \
                language AS \"language?: String\", score AS \"score?: f64\", \
                sort AS \"sort?: i64\", content_type AS \"content_type?: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM tv_season_images \
         WHERE season_id = ?1 AND kind = ?2 \
         ORDER BY score IS NULL, score DESC, width IS NULL, width DESC, sort, created_at \
         LIMIT 1",
        season_id,
        kind
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// The best image of a kind for a person — the cache route's origin-URL source.
/// People carry a single headshot today; the same ordering keeps future variant
/// kinds working.
pub async fn find_best_person_kind(
    pool: &SqlitePool,
    person_id: PersonId,
    kind: &str,
) -> Result<Option<MediaImage>, ModelError> {
    sqlx::query_as!(
        MediaImage,
        "SELECT id AS \"id!: ImageId\", kind AS \"kind!: String\", \
                provider AS \"provider!: String\", url AS \"url!: String\", \
                width AS \"width?: i64\", height AS \"height?: i64\", \
                language AS \"language?: String\", score AS \"score?: f64\", \
                sort AS \"sort?: i64\", content_type AS \"content_type?: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM people_images \
         WHERE person_id = ?1 AND kind = ?2 \
         ORDER BY score IS NULL, score DESC, width IS NULL, width DESC, sort, created_at \
         LIMIT 1",
        person_id,
        kind
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// A media item's image row by row id — the art-picker variant routes verify
/// the row belongs to the item before serving or promoting it.
pub async fn find_by_id_and_item(
    pool: &SqlitePool,
    image_id: ImageId,
    media_item_id: ItemId,
) -> Result<Option<MediaImage>, ModelError> {
    sqlx::query_as!(
        MediaImage,
        "SELECT id AS \"id!: ImageId\", kind AS \"kind!: String\", \
                provider AS \"provider!: String\", url AS \"url!: String\", \
                width AS \"width?: i64\", height AS \"height?: i64\", \
                language AS \"language?: String\", score AS \"score?: f64\", \
                sort AS \"sort?: i64\", content_type AS \"content_type?: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\", \
                created_at AS \"created_at!: i64\", updated_at AS \"updated_at!: i64\" \
         FROM media_item_images \
         WHERE id = ?1 AND media_item_id = ?2",
        image_id,
        media_item_id
    )
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// A cached row's content-type by table + row id — re-read after a concurrent
/// cache fill whose write-actor update may not have landed yet; unknown tables
/// yield `None`.
pub async fn find_content_type(
    pool: &SqlitePool,
    table: TableName,
    image_id: ImageId,
) -> Result<Option<String>, ModelError> {
    match table {
        TableName::MediaItemImages => sqlx::query_scalar!(
            "SELECT content_type AS \"content_type?: String\" \
             FROM media_item_images WHERE id = ?1",
            &image_id
        )
        .fetch_optional(pool)
        .await
        .map(Option::flatten)
        .map_err(|e| ModelError::DatabaseError(e.to_string())),
        TableName::TvShowImages => sqlx::query_scalar!(
            "SELECT content_type AS \"content_type?: String\" \
             FROM tv_show_images WHERE id = ?1",
            &image_id
        )
        .fetch_optional(pool)
        .await
        .map(Option::flatten)
        .map_err(|e| ModelError::DatabaseError(e.to_string())),
        TableName::TvSeasonImages => sqlx::query_scalar!(
            "SELECT content_type AS \"content_type?: String\" \
             FROM tv_season_images WHERE id = ?1",
            &image_id
        )
        .fetch_optional(pool)
        .await
        .map(Option::flatten)
        .map_err(|e| ModelError::DatabaseError(e.to_string())),
        TableName::PeopleImages => sqlx::query_scalar!(
            "SELECT content_type AS \"content_type?: String\" \
             FROM people_images WHERE id = ?1",
            &image_id
        )
        .fetch_optional(pool)
        .await
        .map(Option::flatten)
        .map_err(|e| ModelError::DatabaseError(e.to_string())),
        _ => Ok(None),
    }
}

// `ImageMaintenance` needs every cached row across all four tables (one
// projection query per table) to reconstruct cache paths from (subject, kind).

pub async fn find_cached_items(pool: &SqlitePool) -> Result<Vec<CachedImageRow>, ModelError> {
    sqlx::query_as!(
        CachedImageRow,
        "SELECT id AS \"id!: ImageId\", media_item_id AS \"subject_id!: String\", \
                kind AS \"kind!: String\", provider AS \"provider!: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\" \
         FROM media_item_images WHERE cached_at IS NOT NULL"
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn find_cached_shows(pool: &SqlitePool) -> Result<Vec<CachedImageRow>, ModelError> {
    sqlx::query_as!(
        CachedImageRow,
        "SELECT id AS \"id!: ImageId\", show_id AS \"subject_id!: String\", \
                kind AS \"kind!: String\", provider AS \"provider!: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\" \
         FROM tv_show_images WHERE cached_at IS NOT NULL"
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn find_cached_seasons(pool: &SqlitePool) -> Result<Vec<CachedImageRow>, ModelError> {
    sqlx::query_as!(
        CachedImageRow,
        "SELECT id AS \"id!: ImageId\", season_id AS \"subject_id!: String\", \
                kind AS \"kind!: String\", provider AS \"provider!: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\" \
         FROM tv_season_images WHERE cached_at IS NOT NULL"
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

pub async fn find_cached_people(pool: &SqlitePool) -> Result<Vec<CachedImageRow>, ModelError> {
    sqlx::query_as!(
        CachedImageRow,
        "SELECT id AS \"id!: ImageId\", person_id AS \"subject_id!: String\", \
                kind AS \"kind!: String\", provider AS \"provider!: String\", \
                cached_at AS \"cached_at?: i64\", cached_size AS \"cached_size?: i64\" \
         FROM people_images WHERE cached_at IS NOT NULL"
    )
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}
