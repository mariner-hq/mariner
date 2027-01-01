use super::model::{
    AdminUserWatchStats, LibraryWatchStat, MonthlyWatchStat, PlaybackState, TopWatchedTitle,
    UpsertPlaybackState, UserWatchStats,
};
use crate::models::error::ModelError;
use crate::models::media_metadata::{
    push_content_rating_filter, push_content_rating_filter_on, push_content_rating_join,
    push_episode_show_rating_join,
};
use crate::write_actor::{WriteActorHandle, WriteCommand};
use crate::{ItemId, LibraryId, PlaybackStateId, UserId};
use mariner_types::ContentRestriction;
use sqlx::{QueryBuilder, Sqlite, SqlitePool};
use tokio::sync::oneshot;

/// One statement gives every returned row the same SQLite snapshot, including
/// the grant, episode/show rating, tombstone and progress checks.
pub async fn visible_snapshots(
    pool: &SqlitePool,
    user: &UserId,
    items: &[ItemId],
    is_admin: bool,
    restriction: Option<&ContentRestriction>,
) -> Result<std::collections::HashMap<ItemId, super::PlaybackSnapshot>, ModelError> {
    use sqlx::{FromRow, Row};
    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT mi.id AS requested, ps.id, ps.user_id, ps.media_item_id, ps.position_seconds, \
         ps.duration_seconds, ps.completed, ps.play_count, ps.created_at, ps.updated_at, \
         COALESCE(f.revision, 0) AS revision, f.receipt \
         FROM media_items mi LEFT JOIN playback_sync f ON f.media_item_id = mi.id AND f.user_id = ",
    );
    query.push_bind(user);
    query.push(
        " LEFT JOIN playback_progress ps ON ps.media_item_id = mi.id AND ps.user_id = f.user_id",
    );
    if !is_admin {
        query.push(" JOIN user_libraries ul ON ul.library_id = mi.library_id AND ul.user_id = ");
        query.push_bind(user);
    }
    push_content_rating_join(&mut query, restriction, "mi.id");
    push_episode_show_rating_join(&mut query, restriction, "mi.id", "sync");
    query.push(" WHERE mi.missing_since IS NULL AND mi.id IN (");
    let mut ids = query.separated(", ");
    for item in items {
        ids.push_bind(item);
    }
    query.push(")");
    push_content_rating_filter(&mut query, restriction);
    push_content_rating_filter_on(&mut query, restriction, "sync_show.content_rating");
    query
        .build()
        .fetch_all(pool)
        .await?
        .into_iter()
        .map(|row| {
            let state = row
                .try_get::<Option<&str>, _>("id")?
                .map(|_| PlaybackState::from_row(&row))
                .transpose()?;
            Ok((
                row.try_get("requested")?,
                super::PlaybackSnapshot {
                    revision: row.try_get("revision")?,
                    receipt: row.try_get("receipt")?,
                    state,
                },
            ))
        })
        .collect()
}

/// Cap for the continue-watching strip, so a heavy watcher never pays full
/// enrichment for hundreds of in-progress items on every load.
pub const CONTINUE_WATCHING_LIMIT: i64 = 50;

/// Fetch cap for the home feed's up-next rail. It is wider than the rail's own
/// card cap because the grant filter runs on this window: a fetch capped first
/// would let revoked libraries crowd out watchable shows.
pub const UP_NEXT_SCAN: i64 = 50;

/// One "up next" recommendation: the episode after a show's furthest finished
/// one, resolved by sequence position rather than recency, so re-watching an
/// old episode cannot rewind it.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct UpNextEpisode {
    pub media_item_id: ItemId,
    /// Read by the grant filter — the service never loads the item to learn it.
    pub library_id: LibraryId,
    pub show_title: String,
    pub season_number: i64,
    /// Unlinked files are skipped: a candidate must sit at a sequence position.
    pub episode_number: i64,
    /// `updated_at` of the finished episode this builds on — the ordering key.
    pub anchor_updated_at: i64,
}

/// Upsert a playback position for a (user, item) pair.
///
/// One row per pair: a fresh insert, otherwise the position, duration,
/// completion flag and `updated_at` are replaced in place while `created_at` is
/// preserved. The single atomic statement also maintains `play_count` with no
/// read-modify-write, so a concurrent update cannot clobber a completion.
pub async fn upsert(
    _pool: &SqlitePool,
    write_actor: &WriteActorHandle,
    params: &UpsertPlaybackState,
) -> Result<PlaybackState, ModelError> {
    let (tx, rx) = oneshot::channel();
    write_actor
        .send_high(WriteCommand::UpsertPlaybackState {
            id: PlaybackStateId::new(),
            params: params.clone(),
            reply: tx,
        })
        .await
        .map_err(ModelError::from)?;
    rx.await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))?
        .map_err(ModelError::from)
}

/// Find the resume state for a (user, item) pair, if any. Streaming tasks use
/// this to tell the player where to resume; the pair is unique, so at most one
/// row matches.
pub async fn find_by_user_and_item(
    pool: &SqlitePool,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<Option<PlaybackState>, ModelError> {
    let mut conn = pool.acquire().await?;
    read_state(&mut conn, user_id, media_item_id).await
}

async fn read_state(
    conn: &mut sqlx::SqliteConnection,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<Option<PlaybackState>, ModelError> {
    sqlx::query_as!(
        PlaybackState,
        "SELECT id AS \"id!: PlaybackStateId\", \
                user_id AS \"user_id!: UserId\", \
                media_item_id AS \"media_item_id!: ItemId\", \
                position_seconds AS \"position_seconds!: f64\", \
                duration_seconds AS \"duration_seconds!: f64\", \
                completed AS \"completed!: bool\", \
                play_count AS \"play_count!: i64\", \
                created_at AS \"created_at!: i64\", \
                updated_at AS \"updated_at!: i64\" \
         FROM playback_progress WHERE user_id = ?1 AND media_item_id = ?2",
        user_id,
        media_item_id
    )
    .fetch_optional(conn)
    .await
    .map_err(ModelError::from)
}

/// Read both halves under the same SQLite snapshot, including after a reset.
pub async fn snapshot(
    pool: &SqlitePool,
    user: &UserId,
    item: &ItemId,
) -> Result<super::PlaybackSnapshot, ModelError> {
    let mut tx = pool.begin().await?;
    let fence = sqlx::query!(
        "SELECT revision, receipt FROM playback_sync WHERE user_id = ? AND media_item_id = ?",
        user,
        item
    )
    .fetch_optional(&mut *tx)
    .await?;
    let state = read_state(&mut tx, user.clone(), item.clone()).await?;
    tx.commit().await?;
    Ok(super::PlaybackSnapshot {
        revision: fence.as_ref().map_or(0, |row| row.revision),
        receipt: fence.and_then(|row| row.receipt),
        state,
    })
}

pub async fn compare_and_set(
    actor: &WriteActorHandle,
    mutation: super::PlaybackMutation,
) -> Result<bool, ModelError> {
    let (reply, result) = oneshot::channel();
    actor
        .send_high(WriteCommand::ComparePlayback { mutation, reply })
        .await?;
    let changed = result
        .await
        .map_err(|_| ModelError::WriteUnavailable("write actor stopped".to_string()))??;
    Ok(changed == 1)
}

/// The SQL predicates compare position × 100 against duration × percent.
/// Preserve whole profile percentages exactly, including 7 and 14.
#[derive(Clone, Copy)]
pub struct ProgressFloor(f64);

impl ProgressFloor {
    pub fn from_percent(percent: u8) -> Result<Self, ModelError> {
        if percent > 100 {
            return Err(ModelError::InvalidModel("progress percent outside 0..=100"));
        }
        Ok(Self(f64::from(percent)))
    }
}

/// Existing repository callers supply a fraction of the duration.
impl TryFrom<f64> for ProgressFloor {
    type Error = ModelError;
    fn try_from(fraction: f64) -> Result<Self, Self::Error> {
        if !(0.0..=1.0).contains(&fraction) {
            return Err(ModelError::InvalidModel("progress fraction outside 0..=1"));
        }
        Ok(Self(fraction * 100.0))
    }
}

fn checked_floor(value: impl TryInto<ProgressFloor>) -> Result<ProgressFloor, ModelError> {
    value
        .try_into()
        .map_err(|_| ModelError::InvalidModel("invalid progress floor"))
}

/// Continue-watching: in-progress rows at or above the ignore floor, most
/// recently updated first. The floor comparison is pushed into SQL so the filter
/// is per-row, and `restriction` covers the item's own rating plus, for an
/// episode, its show's (series are rated at the show level).
pub async fn find_continue_watching(
    pool: &SqlitePool,
    user_id: UserId,
    ignore_floor: impl TryInto<ProgressFloor>,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<PlaybackState>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT ps.id, ps.user_id, ps.media_item_id, ps.position_seconds, \
                    ps.duration_seconds, ps.completed, ps.play_count, ps.created_at, ps.updated_at \
         FROM playback_progress ps \
         JOIN media_items mi ON mi.id = ps.media_item_id",
    );
    push_content_rating_join(&mut builder, restriction, "ps.media_item_id");
    push_episode_show_rating_join(&mut builder, restriction, "ps.media_item_id", "cw");
    builder.push(" WHERE ps.user_id = ");
    builder.push_bind(user_id);
    builder.push(" AND ps.completed = 0 AND ps.position_seconds * 100 >= ");
    builder.push_bind(checked_floor(ignore_floor)?.0);
    builder.push(" * ps.duration_seconds AND mi.missing_since IS NULL");
    push_content_rating_filter(&mut builder, restriction);
    push_content_rating_filter_on(&mut builder, restriction, "cw_show.content_rating");
    // `ps.id DESC` relies on UUID v7 time-ordering to order newest-first
    // within the same `updated_at` second.
    builder.push(" ORDER BY ps.updated_at DESC, ps.id DESC");
    builder.push(" LIMIT ");
    builder.push_bind(CONTINUE_WATCHING_LIMIT);

    builder
        .build_query_as::<PlaybackState>()
        .fetch_all(pool)
        .await
        .map_err(ModelError::from)
}

/// Up next: one recommendation per show the viewer has finished an episode of —
/// the first present episode after the furthest finished one, skipping files the
/// scanner marked missing.
///
/// A show whose candidate already sits on continue-watching (same per-row
/// predicate as [`find_continue_watching`], so an episode merely opened at 0%
/// never suppresses its show) or is filtered by `restriction` contributes no
/// row, never a skip-ahead. Ordered by the finished episode's `updated_at` and
/// capped at [`UP_NEXT_SCAN`]; the caps bound the payload, not the scan.
pub async fn find_up_next(
    pool: &SqlitePool,
    user_id: UserId,
    ignore_floor: impl TryInto<ProgressFloor>,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<UpNextEpisode>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "WITH finished AS ( \
             SELECT ts.show_id AS show_id, ts.season_number AS season_number, \
                    mi.episode_number AS episode_number, ps.updated_at AS anchor_updated_at, \
                    ROW_NUMBER() OVER ( \
                        PARTITION BY ts.show_id \
                        ORDER BY ts.season_number DESC, mi.episode_number DESC, ps.updated_at DESC \
                    ) AS rn \
             FROM playback_progress ps \
             JOIN media_items mi ON mi.id = ps.media_item_id \
             JOIN tv_seasons ts ON ts.id = mi.season_id \
             WHERE ps.user_id = ",
    );
    builder.push_bind(user_id.clone());
    builder.push(
        " AND ps.completed = 1 AND mi.episode_number IS NOT NULL \
         ) \
         SELECT cand.id AS media_item_id, cand.library_id AS library_id, \
                sh.title AS show_title, \
                cts.season_number AS season_number, cand.episode_number AS episode_number, \
                f.anchor_updated_at AS anchor_updated_at \
         FROM finished f \
         JOIN tv_shows sh ON sh.id = f.show_id \
         JOIN media_items cand ON cand.id = ( \
             SELECT nxt.id FROM media_items nxt \
             JOIN tv_seasons nts ON nts.id = nxt.season_id \
             WHERE nts.show_id = f.show_id \
               AND nxt.episode_number IS NOT NULL \
               AND nxt.missing_since IS NULL \
               AND (nts.season_number > f.season_number \
                    OR (nts.season_number = f.season_number \
                        AND nxt.episode_number > f.episode_number)) \
               ORDER BY nts.season_number, nxt.episode_number LIMIT 1 \
         ) \
         JOIN tv_seasons cts ON cts.id = cand.season_id \
         LEFT JOIN playback_progress nps ON nps.user_id = ",
    );
    builder.push_bind(user_id);
    builder.push(" AND nps.media_item_id = cand.id");
    push_content_rating_join(&mut builder, restriction, "cand.id");
    builder.push(
        " WHERE f.rn = 1 \
           AND (nps.id IS NULL OR nps.completed = 1 OR nps.position_seconds * 100 < ",
    );
    builder.push_bind(checked_floor(ignore_floor)?.0);
    builder.push(" * nps.duration_seconds)");
    push_content_rating_filter(&mut builder, restriction);
    push_content_rating_filter_on(&mut builder, restriction, "sh.content_rating");
    builder.push(
        " ORDER BY f.anchor_updated_at DESC, cand.id \
         LIMIT ",
    );
    builder.push_bind(UP_NEXT_SCAN);

    builder
        .build_query_as::<UpNextEpisode>()
        .fetch_all(pool)
        .await
        .map_err(ModelError::from)
}

/// Aggregate watch stats for one user: totals plus six zero-padded months.
pub async fn stats_for_user(
    pool: &SqlitePool,
    user_id: UserId,
) -> Result<UserWatchStats, ModelError> {
    let mut tx = pool.begin().await?;
    let stats = read_watch_stats(&mut tx, &user_id).await?;
    tx.commit().await?;
    Ok(stats)
}

async fn read_watch_stats(
    conn: &mut sqlx::SqliteConnection,
    user_id: &UserId,
) -> Result<UserWatchStats, ModelError> {
    struct StatsTotals {
        total_watched_seconds: i64,
        total_completed_items: i64,
        total_plays: i64,
    }

    let totals = sqlx::query_as!(
        StatsTotals,
        "SELECT CAST(COALESCE(SUM(watched_seconds), 0) AS INTEGER) \
                    AS \"total_watched_seconds!: i64\", \
                COUNT(*) AS \"total_completed_items!: i64\", \
                CAST(COALESCE(SUM(play_count), 0) AS INTEGER) AS \"total_plays!: i64\" \
         FROM playback_lifetime WHERE user_id = ?1",
        user_id
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(ModelError::from)?;

    let now = crate::util::now_secs().unwrap_or(0);
    let month_keys = recent_month_keys(now);
    let cutoff = month_keys[0].as_str();
    struct MonthlyWatchRow {
        month: String,
        watched_seconds: i64,
    }
    let rows = sqlx::query_as!(
        MonthlyWatchRow,
        "SELECT m.month AS \"month!: String\", \
                CAST(SUM(m.watched_seconds) AS INTEGER) AS \"watched_seconds!: i64\" \
         FROM playback_state ps JOIN playback_watch_months m ON m.playback_id = ps.id \
         WHERE ps.user_id = ?1 AND m.month >= ?2 GROUP BY m.month",
        user_id,
        cutoff
    )
    .fetch_all(conn)
    .await
    .map_err(ModelError::from)?;

    // Zero-pad the last six calendar months.
    let mut monthly: Vec<MonthlyWatchStat> = Vec::with_capacity(6);
    for month in month_keys {
        let watched = rows
            .iter()
            .find(|row| row.month == month)
            .map(|row| row.watched_seconds)
            .unwrap_or(0);
        monthly.push(MonthlyWatchStat {
            month,
            watched_seconds: watched,
        });
    }

    Ok(UserWatchStats {
        total_watched_seconds: totals.total_watched_seconds,
        total_completed_items: totals.total_completed_items,
        total_plays: totals.total_plays,
        monthly,
    })
}

/// Admin user-detail stats: the light totals plus in-progress count, a
/// per-library breakdown and the top watched titles. Started titles include
/// both lifetime completions and current progress without double-counting.
pub async fn admin_stats_for_user(
    pool: &SqlitePool,
    user_id: UserId,
) -> Result<AdminUserWatchStats, ModelError> {
    // Both sides of the completion rate must describe the same snapshot.
    // The unique viewer/item key makes this union distinct even mid-rewatch.
    let mut tx = pool.begin().await?;
    let totals = read_watch_stats(&mut tx, &user_id).await?;
    let titles = sqlx::query!(
        "SELECT COUNT(*) AS \"started!: i64\", \
                COUNT(CASE WHEN has_progress = 1 AND completed = 0 THEN 1 END) AS \"in_progress!: i64\" \
         FROM playback_state WHERE user_id = ?1 AND (play_count > 0 OR has_progress = 1)",
        user_id
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(ModelError::from)?;

    // The typed alias cannot be referenced by name in ORDER BY, so sort by the
    // same aggregate expression the query returns.
    let library_breakdown = sqlx::query_as!(
        LibraryWatchStat,
        "SELECT mi.library_id AS \"library_id!: LibraryId\", \
                l.name AS \"library_name!: String\", \
                CAST(SUM(ps.watched_seconds) AS INTEGER) \
                    AS \"watched_seconds!: i64\", \
                COUNT(*) AS \"completed_items!: i64\", \
                CAST(COALESCE(SUM(ps.play_count), 0) AS INTEGER) AS \"plays!: i64\" \
         FROM playback_lifetime ps \
         JOIN media_items mi ON mi.id = ps.media_item_id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE ps.user_id = ?1 \
         GROUP BY mi.library_id, l.name \
         ORDER BY 3 DESC",
        user_id
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(ModelError::from)?;

    let top_titles = sqlx::query_as!(
        TopWatchedTitle,
        "SELECT ps.media_item_id AS \"media_item_id!: ItemId\", \
                mm.title AS \"title!: String\", \
                mm.poster_url AS \"poster_url?: String\", \
                CAST(ps.watched_seconds AS INTEGER) \
                    AS \"watched_seconds!: i64\", \
                ps.play_count AS \"plays!: i64\" \
         FROM playback_lifetime ps \
         JOIN media_metadata mm ON mm.media_item_id = ps.media_item_id \
         WHERE ps.user_id = ?1 \
         ORDER BY 4 DESC \
         LIMIT 6",
        user_id
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(ModelError::from)?;
    tx.commit().await?;

    Ok(AdminUserWatchStats {
        totals,
        total_started_items: titles.started,
        in_progress_items: titles.in_progress,
        library_breakdown,
        top_titles,
    })
}

/// The last six calendar months as `YYYY-MM` keys, oldest first.
fn recent_month_keys(now: i64) -> Vec<String> {
    let (mut y, mut m) = ymd_from_secs(now);
    let mut keys = Vec::with_capacity(6);
    for _ in 0..6 {
        keys.push(format!("{y:04}-{m:02}"));
        m -= 1;
        if m == 0 {
            m = 12;
            y -= 1;
        }
    }
    keys.reverse();
    keys
}

/// Calendar `(year, month)` from unix seconds (Howard Hinnant's
/// civil-from-days algorithm).
fn ymd_from_secs(now: i64) -> (i64, i64) {
    let days_since_epoch = now.max(0) / 86400;
    let z = days_since_epoch + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m)
}
