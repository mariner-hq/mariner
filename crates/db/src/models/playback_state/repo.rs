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
    pool: &SqlitePool,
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    rx.await
        .map_err(|_| ModelError::DatabaseError("write actor stopped".to_string()))?
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    find_by_user_and_item(pool, params.user_id.clone(), params.media_item_id.clone())
        .await?
        .ok_or_else(|| {
            ModelError::PlaybackStateNotFound(format!(
                "user {}, item {}",
                params.user_id, params.media_item_id
            ))
        })
}

/// Find the resume state for a (user, item) pair, if any. Streaming tasks use
/// this to tell the player where to resume; the pair is unique, so at most one
/// row matches.
pub async fn find_by_user_and_item(
    pool: &SqlitePool,
    user_id: UserId,
    media_item_id: ItemId,
) -> Result<Option<PlaybackState>, ModelError> {
    sqlx::query_as::<_, PlaybackState>(
        "SELECT id, user_id, media_item_id, position_seconds, duration_seconds, \
                    completed, play_count, created_at, updated_at \
         FROM playback_state WHERE user_id = ?1 AND media_item_id = ?2",
    )
    .bind(user_id)
    .bind(media_item_id)
    .fetch_optional(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Continue-watching: in-progress rows at or above the ignore floor, most
/// recently updated first. The floor comparison is pushed into SQL so the filter
/// is per-row, and `restriction` covers the item's own rating plus, for an
/// episode, its show's (series are rated at the show level).
pub async fn find_continue_watching(
    pool: &SqlitePool,
    user_id: UserId,
    ignore_floor: f64,
    restriction: Option<&ContentRestriction>,
) -> Result<Vec<PlaybackState>, ModelError> {
    let mut builder = QueryBuilder::<Sqlite>::new(
        "SELECT ps.id, ps.user_id, ps.media_item_id, ps.position_seconds, \
                    ps.duration_seconds, ps.completed, ps.play_count, ps.created_at, ps.updated_at \
         FROM playback_state ps \
         JOIN media_items mi ON mi.id = ps.media_item_id",
    );
    push_content_rating_join(&mut builder, restriction, "ps.media_item_id");
    push_episode_show_rating_join(&mut builder, restriction, "ps.media_item_id", "cw");
    builder.push(" WHERE ps.user_id = ");
    builder.push_bind(user_id);
    builder.push(" AND ps.completed = 0 AND ps.position_seconds >= ");
    builder.push_bind(ignore_floor);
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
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
    ignore_floor: f64,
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
             FROM playback_state ps \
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
         LEFT JOIN playback_state nps ON nps.user_id = ",
    );
    builder.push_bind(user_id);
    builder.push(" AND nps.media_item_id = cand.id");
    push_content_rating_join(&mut builder, restriction, "cand.id");
    builder.push(
        " WHERE f.rn = 1 \
           AND (nps.id IS NULL OR nps.completed = 1 OR nps.position_seconds < ",
    );
    builder.push_bind(ignore_floor);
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
        .map_err(|e| ModelError::DatabaseError(e.to_string()))
}

/// Aggregate watch stats for one user: totals plus six zero-padded months.
pub async fn stats_for_user(
    pool: &SqlitePool,
    user_id: UserId,
) -> Result<UserWatchStats, ModelError> {
    let totals: (i64, i64, i64) = sqlx::query_as(
        "SELECT CAST(COALESCE(SUM(duration_seconds * play_count), 0) AS INTEGER), \
                COUNT(*), CAST(COALESCE(SUM(play_count), 0) AS INTEGER) \
         FROM playback_state \
         WHERE user_id = ?1 AND completed = 1",
    )
    .bind(user_id.clone())
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let now = crate::util::now_secs().unwrap_or(0);
    let month_keys = recent_month_keys(now);
    // The SQL cutoff must be the start of the oldest bucket month: a sliding
    // 183-day cutoff would drop up to ~24h of the earliest month near month
    // boundaries, so the filter and the zero-padded buckets could disagree.
    let cutoff = month_start_secs(month_keys[0].as_str());
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT strftime('%Y-%m', datetime(updated_at, 'unixepoch')) AS month, \
                CAST(SUM(duration_seconds * play_count) AS INTEGER) \
         FROM playback_state \
         WHERE user_id = ?1 AND completed = 1 AND updated_at >= ?2 \
         GROUP BY month ORDER BY month",
    )
    .bind(user_id.clone())
    .bind(cutoff)
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    // Zero-pad the last six calendar months.
    let mut monthly: Vec<MonthlyWatchStat> = Vec::with_capacity(6);
    for month in month_keys {
        let watched = rows
            .iter()
            .find(|(m, _)| *m == month)
            .map(|(_, s)| *s)
            .unwrap_or(0);
        monthly.push(MonthlyWatchStat {
            month,
            watched_seconds: watched,
        });
    }

    Ok(UserWatchStats {
        total_watched_seconds: totals.0,
        total_completed_items: totals.1,
        total_plays: totals.2,
        monthly,
    })
}

/// Admin user-detail stats: the light totals plus in-progress count, a
/// per-library breakdown and the top watched titles. Every aggregate counts
/// completed rows only, matching [`stats_for_user`].
pub async fn admin_stats_for_user(
    pool: &SqlitePool,
    user_id: UserId,
) -> Result<AdminUserWatchStats, ModelError> {
    let totals = stats_for_user(pool, user_id.clone()).await?;

    let in_progress_items: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM playback_state WHERE user_id = ?1 AND completed = 0",
    )
    .bind(user_id.clone())
    .fetch_one(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let library_breakdown: Vec<LibraryWatchStat> = sqlx::query_as(
        "SELECT mi.library_id AS library_id, l.name AS library_name, \
                CAST(COALESCE(SUM(ps.duration_seconds * ps.play_count), 0) AS INTEGER) \
                    AS watched_seconds, \
                COUNT(*) AS completed_items, \
                CAST(COALESCE(SUM(ps.play_count), 0) AS INTEGER) AS plays \
         FROM playback_state ps \
         JOIN media_items mi ON mi.id = ps.media_item_id \
         JOIN libraries l ON l.id = mi.library_id \
         WHERE ps.user_id = ?1 AND ps.completed = 1 \
         GROUP BY mi.library_id, l.name \
         ORDER BY watched_seconds DESC",
    )
    .bind(user_id.clone())
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    let top_titles: Vec<TopWatchedTitle> = sqlx::query_as(
        "SELECT ps.media_item_id AS media_item_id, mm.title AS title, \
                mm.poster_url AS poster_url, \
                CAST(COALESCE(SUM(ps.duration_seconds * ps.play_count), 0) AS INTEGER) \
                    AS watched_seconds, \
                CAST(COALESCE(SUM(ps.play_count), 0) AS INTEGER) AS plays \
         FROM playback_state ps \
         JOIN media_metadata mm ON mm.media_item_id = ps.media_item_id \
         WHERE ps.user_id = ?1 AND ps.completed = 1 \
         GROUP BY ps.media_item_id, mm.title, mm.poster_url \
         ORDER BY watched_seconds DESC \
         LIMIT 6",
    )
    .bind(user_id.clone())
    .fetch_all(pool)
    .await
    .map_err(|e| ModelError::DatabaseError(e.to_string()))?;

    Ok(AdminUserWatchStats {
        totals,
        in_progress_items,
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

/// Unix seconds at the start of the month named by a `YYYY-MM` key — the lower
/// bound for the monthly-bucket query.
fn month_start_secs(month_key: &str) -> i64 {
    let (y, m) = month_key
        .split_once('-')
        .map(|(y, m)| (y.parse::<i64>().unwrap_or(0), m.parse::<i64>().unwrap_or(0)))
        .unwrap_or((0, 0));
    let mut days = 0i64;
    for year in 1970..y {
        days += 365 + is_leap(year) as i64;
    }
    for month in 1..m {
        days += days_in_month(y, month);
    }
    days * 86400
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(y) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}
