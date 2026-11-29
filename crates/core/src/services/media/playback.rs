//! Playback service — where a user left off.
//!
//! One business capability: record resume positions, surface continue-watching,
//! and resolve TV "next up". Streaming tasks call
//! [`PlaybackService::update_position`] from the player, and read
//! [`PlaybackService::get_state`] before starting a stream.

use crate::parental::ContentRestriction;
use crate::services::access;
use crate::services::parental::{assert_item_viewable, item_is_viewable};
use crate::services::ServiceError;
use crate::util;
use crate::{ItemId, UserId};
use mariner_db::models::error::ModelError;
use mariner_db::models::playback_state::{self, PlaybackState, UpsertPlaybackState};
use mariner_db::models::{media_item, technical_info, tv_season, MediaItem};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashSet;

/// A position update at or above this fraction of the item's duration marks
/// it `completed` — mirrors the industry-standard credits-skipping convention
/// rather than requiring 100%.
pub const COMPLETION_THRESHOLD: f64 = 0.95;

/// A position update below this fraction of the item's duration creates no
/// resume row at all — prevents accidental brief opens from cluttering
/// continue-watching.
pub const IGNORE_FLOOR: f64 = 0.05;

/// Outcome of a position update.
#[derive(Debug, Clone, PartialEq)]
pub enum PositionUpdate {
    /// The update was below the ignore floor — no row was created and any
    /// existing row was left untouched.
    BelowFloor,
    /// The row was upserted, in-progress or flipped to completed.
    Saved(PlaybackState),
}

/// The up-next rail's card cap, applied after the grant filter — the repository
/// fetches a wider window ([`playback_state::UP_NEXT_SCAN`]) so revoked grants
/// can't crowd out shows the viewer can still watch.
pub const UP_NEXT_LIMIT: usize = 12;

/// One "up next" recommendation: the episode to play next for a show the
/// viewer has finished at least one episode of. Carries the id, not a loaded
/// item — the home feed enriches every rail in one pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpNextRecommendation {
    /// The episode to play next.
    pub item_id: ItemId,
    /// The show's title — the card's `Show · S2E5` context line.
    pub show_title: String,
    /// The recommended episode's season number.
    pub season_number: i64,
}

/// Per-session start options (: a cohesive parameter object instead
/// of a growing argument list — mirroring [`crate::services::HlsSessionOptions`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct PlaybackSessionOptions {
    /// Where playback starts — a resume/seek session starts its row there
    /// instead of 0.
    pub position_seconds: f64,
    /// The item's probed duration — authoritative for completion.
    pub duration_seconds: f64,
}

/// Playback resume capability: positions, continue-watching, and TV
/// "next up".
#[derive(Clone)]
pub struct PlaybackService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    /// Recent `start_session` mints, keyed (user, item) — the dedup window
    /// for repeated stream GETs (sonic M7): a seek re-requests the same URL
    /// with a new Range, and re-upserting the row per GET would serialize a
    /// write through the WriteActor and re-publish `StreamStarted` per seek.
    /// Bounded by [`MAX_MINT_ENTRIES`]; entries are ~100 B each.
    recent_mints: RecentMints,
}

/// The `start_session` dedup map: (user, item) → (last mint, position).
type RecentMints = std::sync::Arc<
    tokio::sync::Mutex<std::collections::HashMap<(UserId, ItemId), (std::time::Instant, f64)>>,
>;

/// How long a `start_session` mint dedups repeated GETs for the same item.
const MINT_DEDUP_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);
/// A minted position counts as "moved" (a real seek worth writing) when it
/// differs from the previous mint by more than this.
const MINT_POSITION_EPSILON: f64 = 10.0;
/// Upper bound on the dedup map — prune stale entries past this.
const MAX_MINT_ENTRIES: usize = 512;

impl PlaybackService {
    /// Create a playback service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
            recent_mints: std::sync::Arc::new(tokio::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
        }
    }

    /// Attach a WriteActor handle.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    ///  grant + parental gate for an item, mirroring every other
    /// content surface (browse/stream/subtitle/download): an ungranted or
    /// restricted item reports as not found so the caller never learns it
    /// exists. Returns the item so callers reuse the fetch.
    async fn item_for_user(
        &self,
        user_id: &UserId,
        is_admin: bool,
        media_item_id: &ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<MediaItem, ServiceError> {
        let item = media_item::find_by_id(&self.pool, media_item_id.clone()).await?;
        if !access::can_access_library(&self.pool, is_admin, user_id, &item.library_id).await? {
            return Err(ModelError::MediaItemNotFound(media_item_id.to_string()).into());
        }
        assert_item_viewable(&self.pool, restriction, media_item_id.clone()).await?;
        Ok(item)
    }

    /// Record a playback position for a (user, item) pair.
    ///
    /// Applies the ignore floor and completion threshold against the item's
    /// **probed** duration (from `technical_info`) when one exists — the
    /// player-sent duration is only a fallback. This matters for lazy HLS
    /// streams, whose media-element duration grows with the transcode window;
    /// trusting the client value would mark a 30s-in position of a 2h movie
    /// as 95% complete.
    ///
    /// - `position < 5%` of duration → [`PositionUpdate::BelowFloor`]; an
    ///   existing row is left untouched.
    /// - `position >= 95%` of duration → row saved with `completed = true`
    ///   (the item then drops out of continue-watching).
    /// - otherwise → row saved in-progress.
    ///
    /// One row per (user, item) pair — repeated calls upsert, they never
    /// append. Intended to be called periodically (e.g. every 10s) and on
    /// pause/stop, not on every frame.
    ///
    /// Rejects a non-positive duration or a negative position (client errors)
    /// before any write. A `restriction` reports restricted items as not
    /// found; `is_admin`/the library grant gate ungranted items the same way
    ///
    pub async fn update_position(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        position_seconds: f64,
        duration_seconds: f64,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PositionUpdate, ServiceError> {
        self.item_for_user(&user_id, is_admin, &media_item_id, restriction)
            .await?;

        // The authoritative duration is the probed one; the client value is a
        // fallback for unprobed items. Clamp the position to it so a
        // stale/over-optimistic client can never write position > duration.
        let probed_duration =
            technical_info::find_optional_by_media_item_id(&self.pool, media_item_id.clone())
                .await?
                .and_then(|t| t.duration_seconds)
                .filter(|d| *d > 0.0);
        let effective_duration = probed_duration.unwrap_or(duration_seconds);

        if !effective_duration.is_finite() {
            return Err(ModelError::InvalidModel("duration must be finite").into());
        }
        if effective_duration <= 0.0 {
            return Err(ModelError::InvalidModel("duration must be positive").into());
        }
        if !position_seconds.is_finite() {
            return Err(ModelError::InvalidModel("position must be finite").into());
        }
        if position_seconds < 0.0 {
            return Err(ModelError::InvalidModel("position must be non-negative").into());
        }

        let position = position_seconds.min(effective_duration);

        if position < IGNORE_FLOOR * effective_duration {
            return Ok(PositionUpdate::BelowFloor);
        }

        let completed = position >= COMPLETION_THRESHOLD * effective_duration;
        let updated_at = util::now_secs()?;

        let state = playback_state::upsert(
            &self.pool,
            self.wa()?,
            &UpsertPlaybackState {
                user_id: user_id.clone(),
                media_item_id: media_item_id.clone(),
                position_seconds: position,
                duration_seconds: effective_duration,
                completed,
                updated_at,
            },
        )
        .await?;

        // Debug, not info: players call this periodically (e.g. every 10s),
        // so info would drown the log for active sessions. The per-request
        // trace span and the StreamStarted event cover the info-level view.
        tracing::debug!(
            user_id = %user_id,
            item_id = %media_item_id,
            position_seconds = position,
            duration_seconds = effective_duration,
            completed = completed,
            "playback position saved"
        );

        Ok(PositionUpdate::Saved(state))
    }

    /// Mark an item played or unplayed for a viewer.
    ///
    /// This is the explicit toggle behind Jellyfin's
    /// `POST`/`DELETE /UserPlayedItems/{id}`. Played state is the same
    /// `playback_state.completed` flag the position updater maintains, so an
    /// item marked played drops out of continue-watching and vice versa.
    ///
    /// Marking played writes the position at the item's probed duration (or
    /// the existing row's duration when the item has not been probed), which
    /// keeps the percentage at 100% for clients that render it. Marking
    /// unplayed resets the position to zero and clears `completed`; the
    /// historical `play_count` is preserved.
    ///
    /// A `restriction` reports restricted items as not found; `is_admin`/the
    /// library grant gate ungranted items the same way as the position updater.
    pub async fn set_played(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        played: bool,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PlaybackState, ServiceError> {
        self.item_for_user(&user_id, is_admin, &media_item_id, restriction)
            .await?;

        let probed_duration =
            technical_info::find_optional_by_media_item_id(&self.pool, media_item_id.clone())
                .await?
                .and_then(|t| t.duration_seconds)
                .filter(|d| *d > 0.0);
        let existing = playback_state::find_by_user_and_item(
            &self.pool,
            user_id.clone(),
            media_item_id.clone(),
        )
        .await?;
        let duration = probed_duration
            .or_else(|| {
                existing
                    .as_ref()
                    .map(|state| state.duration_seconds)
                    .filter(|d| *d > 0.0)
            })
            .unwrap_or(0.0);

        let (position_seconds, completed) = if played {
            (duration, true)
        } else {
            (0.0, false)
        };
        let updated_at = util::now_secs()?;

        let state = playback_state::upsert(
            &self.pool,
            self.wa()?,
            &UpsertPlaybackState {
                user_id: user_id.clone(),
                media_item_id: media_item_id.clone(),
                position_seconds,
                duration_seconds: duration,
                completed,
                updated_at,
            },
        )
        .await?;

        tracing::debug!(
            user_id = %user_id,
            item_id = %media_item_id,
            played,
            "playback played state set"
        );

        Ok(state)
    }

    /// Fetch the saved resume state for a (user, item) pair, if any.
    ///
    /// Streaming tasks call this before playback to tell the player where to
    /// resume. A `restriction` reports restricted items as not found;
    /// `is_admin`/the library grant gate ungranted items the same way
    ///
    pub async fn get_state(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Option<PlaybackState>, ServiceError> {
        self.item_for_user(&user_id, is_admin, &media_item_id, restriction)
            .await?;
        Ok(playback_state::find_by_user_and_item(&self.pool, user_id, media_item_id).await?)
    }

    /// Create or reset a playback session when streaming starts.
    ///
    /// Unlike [`update_position`](Self::update_position), this bypasses the
    /// [`IGNORE_FLOOR`] — the streaming endpoint must create a session row
    /// even at position=0 so the player's subsequent `update_position` calls
    /// find an existing row to update. `position_seconds` is where playback
    /// starts (a resume/seek session starts its row there instead of 0).
    ///
    /// Repeated calls reset the position (upsert on the (user, item) pair;
    /// `created_at` is preserved from the first call). A `restriction`
    /// reports restricted items as not found; `is_admin`/the library grant
    /// gate ungranted items the same way.
    pub async fn start_session(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        options: PlaybackSessionOptions,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PlaybackState, ServiceError> {
        self.item_for_user(&user_id, is_admin, &media_item_id, restriction)
            .await?;

        // Dedup repeated stream GETs: within the window, a GET whose position
        // hasn't moved meaningfully returns the existing row without a write
        // (the initial GET mints; the player's 10 s position saves keep the
        // row fresh). A position that moved (real seek / anchored resume)
        // still writes through. The map is bounded; stale entries are pruned
        // on insert past [`MAX_MINT_ENTRIES`].
        let key = (user_id.clone(), media_item_id.clone());
        let dedup_hit = {
            let recent = self.recent_mints.lock().await;
            match recent.get(&key) {
                Some((minted_at, minted_pos)) => {
                    let fresh = minted_at.elapsed() < MINT_DEDUP_WINDOW;
                    let moved =
                        (minted_pos - options.position_seconds).abs() > MINT_POSITION_EPSILON;
                    fresh && !moved
                }
                None => false,
            }
        };
        if dedup_hit {
            // A minted row exists for a fresh, unmoved GET — return it without
            // re-serializing a write (the map lock is released before the DB
            // read). If the row somehow vanished (a raced/failed upsert),
            // fall through and mint.
            if let Some(state) = playback_state::find_by_user_and_item(
                &self.pool,
                user_id.clone(),
                media_item_id.clone(),
            )
            .await?
            {
                return Ok(state);
            }
        }
        {
            let mut recent = self.recent_mints.lock().await;
            if recent.len() >= MAX_MINT_ENTRIES {
                recent.retain(|_, (at, _)| at.elapsed() < MINT_DEDUP_WINDOW);
            }
            recent.insert(key, (std::time::Instant::now(), options.position_seconds));
            // Exact cap: a burst of fresh mints can pass the retain — evict
            // the oldest entry to keep the map at MAX.
            if recent.len() > MAX_MINT_ENTRIES {
                if let Some(oldest) = recent
                    .iter()
                    .min_by_key(|(_, (at, _))| *at)
                    .map(|(k, _)| k.clone())
                {
                    recent.remove(&oldest);
                }
            }
        }

        let updated_at = util::now_secs()?;
        let state = playback_state::upsert(
            &self.pool,
            self.wa()?,
            &UpsertPlaybackState {
                user_id,
                media_item_id,
                position_seconds: options.position_seconds,
                duration_seconds: options.duration_seconds,
                completed: false,
                updated_at,
            },
        )
        .await?;
        Ok(state)
    }

    /// Continue-watching: in-progress rows with a position at or above the
    /// 5% ignore floor, most recently updated first.
    ///
    /// Completed rows are excluded — they live on the "next up" surface
    /// instead, which is distinct. `restriction` excludes restricted items at
    /// the query layer; `is_admin`/the library grant filter out rows for
    /// libraries the user is no longer granted.
    pub async fn continue_watching(
        &self,
        user_id: UserId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Vec<PlaybackState>, ServiceError> {
        let states = playback_state::find_continue_watching(
            &self.pool,
            user_id.clone(),
            IGNORE_FLOOR,
            restriction,
        )
        .await?;
        if is_admin {
            return Ok(states);
        }
        // A row can outlive its grant (revoked library, or written before the
        // grant gate existed) — never surface it. Filter to granted libraries.
        let granted = access::granted_library_ids(&self.pool, &user_id).await?;
        let ids: Vec<ItemId> = states.iter().map(|s| s.media_item_id.clone()).collect();
        let allowed: HashSet<ItemId> = media_item::find_by_ids(&self.pool, &ids)
            .await?
            .into_iter()
            .filter(|i| granted.contains(&i.library_id))
            .map(|i| i.id)
            .collect();
        Ok(states
            .into_iter()
            .filter(|s| allowed.contains(&s.media_item_id))
            .collect())
    }

    /// Up next: one recommendation per show the viewer has finished at least
    /// one episode of — the first present, not-already-in-progress episode
    /// after the furthest finished one, most recently progressed show first.
    ///
    /// The sequence walk and the restriction filter live in the repository read;
    /// this adds the non-admin grant filter (as [`PlaybackService::continue_watching`]
    /// does) and the rail's card cap.
    pub async fn up_next(
        &self,
        user_id: UserId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Vec<UpNextRecommendation>, ServiceError> {
        let rows =
            playback_state::find_up_next(&self.pool, user_id.clone(), IGNORE_FLOOR, restriction)
                .await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }

        let granted = if is_admin {
            None
        } else {
            Some(access::granted_library_ids(&self.pool, &user_id).await?)
        };

        Ok(rows
            .into_iter()
            .filter(|row| {
                !granted
                    .as_ref()
                    .is_some_and(|granted| !granted.contains(&row.library_id))
            })
            .take(UP_NEXT_LIMIT)
            .map(|row| UpNextRecommendation {
                item_id: row.media_item_id,
                show_title: row.show_title,
                season_number: row.season_number,
            })
            .collect())
    }

    /// Resolve the "next up" episode after a completed episode.
    ///
    /// TV only: the next episode in the same season, falling back to the
    /// first episode of the next season. Returns `None` for non-episodes
    /// (movies/music) and when the episode is the last of its show.
    ///
    /// Playback completion is the caller's trigger — this method resolves
    /// the episode sequence and does not itself read `playback_state` (the
    /// completion check is a separate [`PlaybackService::get_state`] call by
    /// the caller). A `restriction` reports a restricted starting item as not
    /// found and suppresses a restricted next episode (returns `None`, as if
    /// the show had ended). `is_admin`/the library grant gate ungranted
    /// starting items the same way.
    pub async fn next_up(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Option<MediaItem>, ServiceError> {
        let item = self
            .item_for_user(&user_id, is_admin, &media_item_id, restriction)
            .await?;
        let season_id = match item.season_id {
            Some(season_id) => season_id,
            // Movies and music have no episode sequence.
            None => return Ok(None),
        };
        let episode_number = match item.episode_number {
            Some(episode_number) => episode_number,
            // Unlinked file inside a season — no sequence position.
            None => return Ok(None),
        };

        let season = tv_season::find_by_id(&self.pool, season_id).await?;
        let next = media_item::find_next_after_episode(
            &self.pool,
            &media_item::NextEpisodeParams {
                show_id: season.show_id,
                season_number: season.season_number,
                episode_number,
            },
        )
        .await?;

        // A restricted next episode is suppressed — same semantics as if the
        // show had ended, no info leak.
        if let Some(next) = next {
            if !item_is_viewable(&self.pool, restriction, next.id.clone()).await? {
                return Ok(None);
            }
            Ok(Some(next))
        } else {
            Ok(None)
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;
    use crate::ShowId;
    use mariner_db::models::library::LibraryType;
    use mariner_db::models::media_item;
    use mariner_db::models::user;
    use mariner_db::models::NewUser;

    const DURATION: f64 = 1000.0;

    struct TestContext {
        #[allow(dead_code)]
        _db: test_support::TestDb,
        pool: sqlx::SqlitePool,
        #[allow(dead_code)]
        handle: mariner_db::write_actor::WriteActorHandle,
        user_id: UserId,
        t: i64,
    }

    async fn insert_user(
        handle: &mariner_db::write_actor::WriteActorHandle,
        _pool: &sqlx::SqlitePool,
        username: &str,
        t: i64,
    ) -> UserId {
        user::insert(
            handle,
            &NewUser {
                username: username.to_owned(),
                password_hash: "$argon2id$v=19$m=65536,t=3,p=4$c29tZXNhbHQ$c29tZWhhc2g".to_owned(),
                display_name: None,
                is_admin: false,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert test user")
        .id
    }

    async fn setup() -> TestContext {
        let db = test_support::test_db().await;
        let t = test_support::now_secs();
        let user_id = insert_user(&db.handle, &db.pool, "testuser", t).await;
        TestContext {
            pool: db.pool.clone(),
            handle: db.handle.clone(),
            user_id,
            t,
            _db: db,
        }
    }

    /// Insert a movie library + item, returning the item id.
    async fn insert_movie_item(
        handle: &mariner_db::write_actor::WriteActorHandle,
        t: i64,
        suffix: &str,
    ) -> ItemId {
        let lib = test_support::seed_library(
            handle,
            &format!("MovieLib_{suffix}"),
            LibraryType::Movie,
            "",
        )
        .await;

        test_support::seed_media_item_with(
            handle,
            &lib.id,
            &format!("/movies/{suffix}.mkv"),
            test_support::SeedMediaItemOptions {
                size: 1_000_000_000,
                mtime: t,
                ..Default::default()
            },
        )
        .await
        .id
    }

    /// Seed a TV library with one show, two seasons, and the given episodes
    /// per season. Returns (library_id, show_id, season1_id, season2_id).
    async fn seed_tv(
        _pool: &sqlx::SqlitePool,
        handle: &mariner_db::write_actor::WriteActorHandle,
        t: i64,
        season1_episodes: &[i64],
        season2_episodes: &[i64],
    ) -> (crate::LibraryId, ShowId, crate::SeasonId, crate::SeasonId) {
        let lib = test_support::seed_library(handle, "TVLib", LibraryType::Tv, "").await;

        let show = test_support::seed_tv_show(handle, &lib.id, "Test Show", None).await;
        let season1 = test_support::seed_tv_season(handle, &show.id, 1).await;
        let season2 = test_support::seed_tv_season(handle, &show.id, 2).await;

        for &ep in season1_episodes {
            insert_episode(handle, lib.id.clone(), season1.id.clone(), ep, t).await;
        }
        for &ep in season2_episodes {
            insert_episode(handle, lib.id.clone(), season2.id.clone(), ep, t).await;
        }

        (lib.id, show.id, season1.id, season2.id)
    }

    async fn insert_episode(
        handle: &mariner_db::write_actor::WriteActorHandle,
        library_id: crate::LibraryId,
        season_id: crate::SeasonId,
        episode_number: i64,
        t: i64,
    ) -> ItemId {
        test_support::seed_media_item_with(
            handle,
            &library_id,
            // season id in the path keeps rows unique across seasons
            // (UNIQUE(library_id, path)).
            &format!("/tv/test_show/s{}e{episode_number:02}.mkv", season_id),
            test_support::SeedMediaItemOptions {
                size: 500_000_000,
                mtime: t,
                season_id: Some(season_id),
                episode_number: Some(episode_number),
                album_id: None,
                track_number: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .id
    }

    /// The episode with the given number inside a season (up-next tests).
    async fn episode_by_number(
        pool: &sqlx::SqlitePool,
        season: &crate::SeasonId,
        number: i64,
    ) -> ItemId {
        media_item::find_by_season_id(pool, season.clone())
            .await
            .expect("episodes")
            .into_iter()
            .find(|e| e.episode_number == Some(number))
            .expect("episode exists")
            .id
    }

    /// Save an explicit playback row — the caller controls the timestamp so
    /// ordering assertions are deterministic.
    async fn save_state(
        ctx: &TestContext,
        media_item_id: &ItemId,
        position: f64,
        completed: bool,
        updated_at: i64,
    ) {
        playback_state::upsert(
            &ctx.pool,
            &ctx.handle,
            &UpsertPlaybackState {
                user_id: ctx.user_id.clone(),
                media_item_id: media_item_id.clone(),
                position_seconds: position,
                duration_seconds: DURATION,
                completed,
                updated_at,
            },
        )
        .await
        .expect("save playback state");
    }

    /// Mark an item missing on disk — the scanner's `missing_since` marker.
    async fn mark_missing(ctx: &TestContext, media_item_id: &ItemId) {
        media_item::mark_missing(&ctx.pool, &ctx.handle, media_item_id.clone(), ctx.t)
            .await
            .expect("mark missing");
    }

    /// Seed one more show (with its season 1 episodes) inside an existing TV
    /// library — library names are unique, so multi-show tests reuse one.
    async fn seed_show_in(
        handle: &mariner_db::write_actor::WriteActorHandle,
        library: &crate::LibraryId,
        title: &str,
        episodes: &[i64],
        t: i64,
    ) -> crate::SeasonId {
        let show = test_support::seed_tv_show(handle, library, title, None).await;
        let season = test_support::seed_tv_season(handle, &show.id, 1).await;

        for &episode in episodes {
            // The season id in the path keeps (library_id, path) unique.
            test_support::seed_media_item_with(
                handle,
                library,
                &format!("/tv/{title}/s{}e{episode:02}.mkv", season.id),
                test_support::SeedMediaItemOptions {
                    size: 500_000_000,
                    mtime: t,
                    season_id: Some(season.id.clone()),
                    episode_number: Some(episode),
                    album_id: None,
                    track_number: None,
                    created_at: t,
                    updated_at: t,
                },
            )
            .await;
        }

        season.id
    }

    // -------------------------------------------------------------------
    // Position updates and thresholds
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn update_position_below_ignore_floor_creates_no_row() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "floor").await;

        // 4% of 1000s = 40s — below the 5% floor.
        let outcome = service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                40.0,
                DURATION,
                true,
                None,
            )
            .await
            .expect("update_position");

        assert_eq!(outcome, PositionUpdate::BelowFloor);
        let state = service
            .get_state(ctx.user_id, item_id, true, None)
            .await
            .expect("get_state");
        assert!(state.is_none(), "below-floor update must create no row");
    }

    #[tokio::test]
    async fn set_played_marks_completion_and_unplayed_resets_position() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "played").await;
        save_state(&ctx, &item_id, 100.0, false, ctx.t).await;

        let played = service
            .set_played(ctx.user_id.clone(), item_id.clone(), true, true, None)
            .await
            .expect("mark played");
        assert!(played.completed);
        assert_eq!(played.position_seconds, DURATION);
        assert_eq!(played.duration_seconds, DURATION);
        assert_eq!(played.play_count, 1, "first completion counts one play");

        let unplayed = service
            .set_played(ctx.user_id.clone(), item_id.clone(), false, true, None)
            .await
            .expect("mark unplayed");
        assert!(!unplayed.completed);
        assert_eq!(unplayed.position_seconds, 0.0);
        assert_eq!(
            unplayed.play_count, 1,
            "unplaying clears completion but preserves the play count"
        );
    }

    #[tokio::test]
    async fn set_played_rejects_ungranted_item() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "played_ungranted").await;

        // The test user is a standard account with no library grants.
        let error = service
            .set_played(ctx.user_id, item_id, true, false, None)
            .await
            .expect_err("ungranted item must be hidden");
        assert!(
            matches!(
                error,
                ServiceError::Repository(ModelError::MediaItemNotFound(_))
            ),
            "got {error:?}"
        );
    }

    #[tokio::test]
    async fn set_played_creates_a_row_for_an_unprobed_item() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "played_unprobed").await;

        let state = service
            .set_played(ctx.user_id, item_id, true, true, None)
            .await
            .expect("mark played");
        assert!(state.completed, "played is recorded even with no duration");
    }

    #[tokio::test]
    async fn update_position_at_ignore_floor_creates_row() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "floor_edge").await;

        // Exactly 5% of 1000s = 50s — at/above the floor creates a row.
        let outcome = service
            .update_position(ctx.user_id, item_id, 50.0, DURATION, true, None)
            .await
            .expect("update_position");

        match outcome {
            PositionUpdate::Saved(state) => {
                assert!(!state.completed);
                assert_eq!(state.position_seconds, 50.0);
            }
            PositionUpdate::BelowFloor => panic!("exactly-at-floor must create a row"),
        }
    }

    #[tokio::test]
    async fn update_position_between_floor_and_threshold_is_in_progress() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "in_progress").await;

        // 50% of 1000s = 500s — in progress, not completed.
        let outcome = service
            .update_position(ctx.user_id, item_id, 500.0, DURATION, true, None)
            .await
            .expect("update_position");

        match outcome {
            PositionUpdate::Saved(state) => assert!(!state.completed),
            PositionUpdate::BelowFloor => panic!("50% is above the floor"),
        }
    }

    #[tokio::test]
    async fn update_position_at_completion_threshold_flips_completed_and_drops_out_of_continue_watching(
    ) {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "complete").await;

        // 95% of 1000s = 950s — at/above the completion threshold.
        let outcome = service
            .update_position(ctx.user_id.clone(), item_id, 950.0, DURATION, true, None)
            .await
            .expect("update_position");

        let state = match outcome {
            PositionUpdate::Saved(state) => state,
            PositionUpdate::BelowFloor => panic!("95% is above the floor"),
        };
        assert!(state.completed, "95% must flip completed to true");

        // Completed rows drop out of continue-watching.
        let watching = service
            .continue_watching(ctx.user_id, true, None)
            .await
            .expect("continue_watching");
        assert!(
            watching.is_empty(),
            "completed item must not appear in continue-watching"
        );
    }

    #[tokio::test]
    async fn rewatch_completions_increment_play_count_but_duplicates_do_not() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "rewatch").await;

        let complete = |state: PositionUpdate| match state {
            PositionUpdate::Saved(state) => state,
            PositionUpdate::BelowFloor => panic!("95% is above the floor"),
        };

        // First completion.
        let first = complete(
            service
                .update_position(
                    ctx.user_id.clone(),
                    item_id.clone(),
                    950.0,
                    DURATION,
                    true,
                    None,
                )
                .await
                .expect("first completion"),
        );
        assert_eq!(first.play_count, 1);

        // A duplicate end-of-item report while still completed is not a new play.
        let duplicate = complete(
            service
                .update_position(
                    ctx.user_id.clone(),
                    item_id.clone(),
                    960.0,
                    DURATION,
                    true,
                    None,
                )
                .await
                .expect("duplicate report"),
        );
        assert_eq!(
            duplicate.play_count, 1,
            "a duplicate report must not double count"
        );

        // Rewatch: progress restarts (below the threshold), then completes again.
        service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                100.0,
                DURATION,
                true,
                None,
            )
            .await
            .expect("restart");
        let rewatch = complete(
            service
                .update_position(
                    ctx.user_id.clone(),
                    item_id.clone(),
                    950.0,
                    DURATION,
                    true,
                    None,
                )
                .await
                .expect("rewatch completion"),
        );
        assert_eq!(rewatch.play_count, 2, "a rewatch counts as a second play");
    }

    #[tokio::test]
    async fn update_position_upserts_a_single_row() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "single_row").await;

        service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                100.0,
                DURATION,
                true,
                None,
            )
            .await
            .expect("first update");
        service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                600.0,
                DURATION,
                true,
                None,
            )
            .await
            .expect("second update");

        // One row per (user, item) pair — latest position wins.
        let watching = service
            .continue_watching(ctx.user_id, true, None)
            .await
            .expect("continue_watching");
        assert_eq!(watching.len(), 1);
        assert_eq!(watching[0].media_item_id, item_id);
        assert_eq!(watching[0].position_seconds, 600.0);
    }

    #[tokio::test]
    async fn update_position_uses_probed_duration_not_the_client_value() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "probed").await;

        // The item's real (probed) duration is 5,000s; a lazy HLS player
        // reports the growing transcode window (~30s) instead. The floor /
        // threshold math must use the probed duration — 40s of a 5000s item
        // is below the 5% floor and must never be treated as 95% of a 30s
        // "duration" (the old bug that marked long movies completed).
        let probed = mariner_media::probe::ProbedTechnicalInfo {
            container: Some("matroska,webm".to_string()),
            video_codec: Some("h264".to_string()),
            audio_codec: Some("aac".to_string()),
            resolution_width: Some(1920),
            resolution_height: Some(1080),
            duration_seconds: Some(5000.0),
            ..mariner_media::probe::ProbedTechnicalInfo::default()
        };
        technical_info::store_probe_result(&ctx.pool, &ctx.handle, item_id.clone(), &probed)
            .await
            .expect("store probe");

        let outcome = service
            .update_position(ctx.user_id.clone(), item_id.clone(), 40.0, 30.0, true, None)
            .await
            .expect("update_position");
        assert_eq!(
            outcome,
            PositionUpdate::BelowFloor,
            "40s of 5000s must stay below the floor despite the client's 30s duration"
        );

        // A position beyond the probed duration is clamped to it, and the
        // row stores the authoritative duration, never the client's.
        let outcome = service
            .update_position(ctx.user_id, item_id, 6000.0, 30.0, true, None)
            .await
            .expect("update_position");
        match outcome {
            PositionUpdate::Saved(state) => {
                assert_eq!(
                    state.position_seconds, 5000.0,
                    "position clamped to probed duration"
                );
                assert_eq!(
                    state.duration_seconds, 5000.0,
                    "row stores the probed duration"
                );
                assert!(state.completed);
            }
            PositionUpdate::BelowFloor => panic!("6000s is far above the floor"),
        }
    }

    #[tokio::test]
    async fn update_position_rejects_non_finite_duration() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "bad_duration_nan").await;

        let err = service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                100.0,
                f64::NAN,
                true,
                None,
            )
            .await
            .expect_err("NaN duration must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidModel(_))
        ));

        let err = service
            .update_position(ctx.user_id, item_id, 100.0, f64::INFINITY, true, None)
            .await
            .expect_err("infinite duration must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidModel(_))
        ));
    }

    #[tokio::test]
    async fn update_position_rejects_non_positive_duration() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "bad_duration").await;

        let err = service
            .update_position(ctx.user_id.clone(), item_id.clone(), 100.0, 0.0, true, None)
            .await
            .expect_err("zero duration must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidModel(_))
        ));

        let err = service
            .update_position(ctx.user_id, item_id, 100.0, -1.0, true, None)
            .await
            .expect_err("negative duration must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidModel(_))
        ));
    }

    #[tokio::test]
    async fn update_position_rejects_non_finite_position() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "bad_position_nan").await;

        let err = service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                f64::NAN,
                DURATION,
                true,
                None,
            )
            .await
            .expect_err("NaN position must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidModel(_))
        ));

        let err = service
            .update_position(ctx.user_id, item_id, f64::INFINITY, DURATION, true, None)
            .await
            .expect_err("infinite position must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidModel(_))
        ));
    }

    #[tokio::test]
    async fn update_position_rejects_negative_position() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "bad_position").await;

        let err = service
            .update_position(ctx.user_id, item_id, -5.0, DURATION, true, None)
            .await
            .expect_err("negative position must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidModel(_))
        ));
    }

    #[tokio::test]
    async fn get_state_returns_saved_position() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "get_state").await;

        service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                300.5,
                DURATION,
                true,
                None,
            )
            .await
            .expect("update_position");

        let state = service
            .get_state(ctx.user_id, item_id, true, None)
            .await
            .expect("get_state")
            .expect("row exists");
        assert_eq!(state.position_seconds, 300.5);
        assert_eq!(state.duration_seconds, DURATION);
    }

    // -------------------------------------------------------------------
    // Continue watching
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn continue_watching_lists_in_progress_above_floor() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_a = insert_movie_item(&ctx.handle, ctx.t, "cw_a").await;
        let item_b = insert_movie_item(&ctx.handle, ctx.t, "cw_b").await;

        // A: 10% (in progress). B: 4% (below floor).
        service
            .update_position(
                ctx.user_id.clone(),
                item_a.clone(),
                100.0,
                DURATION,
                true,
                None,
            )
            .await
            .expect("update A");
        service
            .update_position(
                ctx.user_id.clone(),
                item_b.clone(),
                40.0,
                DURATION,
                true,
                None,
            )
            .await
            .expect("update B");

        let watching = service
            .continue_watching(ctx.user_id, true, None)
            .await
            .expect("continue_watching");
        assert_eq!(watching.len(), 1);
        assert_eq!(watching[0].media_item_id, item_a);
    }

    // -------------------------------------------------------------------
    // Next up — TV only
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn next_up_returns_next_episode_in_same_season() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2, 3], &[]).await;

        let s1e2 = media_item::find_by_season_id(&ctx.pool, season1.clone())
            .await
            .expect("episodes")
            .into_iter()
            .find(|e| e.episode_number == Some(2))
            .expect("s01e02 exists");

        let next = service
            .next_up(ctx.user_id.clone(), s1e2.id, true, None)
            .await
            .expect("next_up")
            .expect("next exists");
        assert_eq!(next.season_id, Some(season1));
        assert_eq!(next.episode_number, Some(3));
    }

    #[tokio::test]
    async fn next_up_resolves_across_season_boundary() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1], &[1]).await;

        // s01e01 is the only episode of season 1 — next up falls back to
        // season 2's first episode.
        let s1e1 = media_item::find_by_season_id(&ctx.pool, season1)
            .await
            .expect("episodes")[0]
            .id
            .clone();

        let next = service
            .next_up(ctx.user_id.clone(), s1e1, true, None)
            .await
            .expect("next_up")
            .expect("next exists");
        assert_eq!(next.season_id, Some(season2));
        assert_eq!(next.episode_number, Some(1));
    }

    #[tokio::test]
    async fn next_up_returns_none_for_last_episode_of_show() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1], &[]).await;

        let s1e1 = media_item::find_by_season_id(&ctx.pool, season1)
            .await
            .expect("episodes")[0]
            .id
            .clone();

        let next = service
            .next_up(ctx.user_id.clone(), s1e1, true, None)
            .await
            .expect("next_up");
        assert!(next.is_none(), "last episode of the show has no next up");
    }

    #[tokio::test]
    async fn next_up_returns_none_for_movie() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "movie").await;

        let next = service
            .next_up(ctx.user_id, item_id, true, None)
            .await
            .expect("next_up");
        assert!(next.is_none(), "movies have no episode sequence");
    }

    #[tokio::test]
    async fn up_next_recommends_the_episode_after_the_furthest_finished_one() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2, 3], &[]).await;

        // S1E2 is finished first, S1E1 later: the recommendation follows the
        // furthest finished POSITION (S1E2), never the most recent write.
        let s1e1 = episode_by_number(&ctx.pool, &season1, 1).await;
        let s1e2 = episode_by_number(&ctx.pool, &season1, 2).await;
        save_state(&ctx, &s1e2, 960.0, true, ctx.t + 1).await;
        save_state(&ctx, &s1e1, 960.0, true, ctx.t + 2).await;

        let up_next = service
            .up_next(ctx.user_id, true, None)
            .await
            .expect("up_next");

        assert_eq!(up_next.len(), 1);
        assert_eq!(
            up_next[0].item_id,
            episode_by_number(&ctx.pool, &season1, 3).await,
            "the recommendation is the episode after the furthest finished one"
        );
        assert_eq!(up_next[0].season_number, 1);
        assert_eq!(up_next[0].show_title, "Test Show");
    }

    #[tokio::test]
    async fn up_next_falls_back_to_the_next_season() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1], &[1, 2]).await;

        let s1e1 = episode_by_number(&ctx.pool, &season1, 1).await;
        save_state(&ctx, &s1e1, 960.0, true, ctx.t).await;

        let up_next = service
            .up_next(ctx.user_id, true, None)
            .await
            .expect("up_next");

        assert_eq!(up_next.len(), 1);
        assert_eq!(
            up_next[0].item_id,
            episode_by_number(&ctx.pool, &season2, 1).await
        );
        assert_eq!(up_next[0].season_number, 2);
    }

    #[tokio::test]
    async fn up_next_ignores_in_progress_only_history() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2], &[]).await;

        // 10% of S1E1 — watched, never finished: no show has a next episode.
        let s1e1 = episode_by_number(&ctx.pool, &season1, 1).await;
        save_state(&ctx, &s1e1, 100.0, false, ctx.t).await;

        let up_next = service
            .up_next(ctx.user_id, true, None)
            .await
            .expect("up_next");
        assert!(
            up_next.is_empty(),
            "only-in-progress history must not populate up next"
        );
    }

    #[tokio::test]
    async fn up_next_skips_a_show_whose_next_episode_is_already_in_progress() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2, 3], &[]).await;

        // S1E1 finished, S1E2 mid-episode: S1E2 is on the continue-watching
        // surface, so the show must not be offered again as up next.
        let s1e1 = episode_by_number(&ctx.pool, &season1, 1).await;
        let s1e2 = episode_by_number(&ctx.pool, &season1, 2).await;
        save_state(&ctx, &s1e1, 960.0, true, ctx.t).await;
        save_state(&ctx, &s1e2, 100.0, false, ctx.t + 1).await;

        let up_next = service
            .up_next(ctx.user_id.clone(), true, None)
            .await
            .expect("up_next");
        assert!(
            up_next.is_empty(),
            "no duplicate of the continue-watching row"
        );

        let watching = service
            .continue_watching(ctx.user_id, true, None)
            .await
            .expect("continue_watching");
        assert_eq!(watching.len(), 1);
        assert_eq!(watching[0].media_item_id, s1e2);
    }

    // -------------------------------------------------------------------
    //  grants — ungranted items report as not found
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn up_next_still_recommends_an_episode_opened_below_the_floor() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2], &[]).await;

        // S1E1 finished, S1E2 merely opened at 0s — below the ignore floor it
        // is not a continue-watching row, so the show stays in up next.
        let s1e1 = episode_by_number(&ctx.pool, &season1, 1).await;
        let s1e2 = episode_by_number(&ctx.pool, &season1, 2).await;
        save_state(&ctx, &s1e1, 960.0, true, ctx.t).await;
        save_state(&ctx, &s1e2, 0.0, false, ctx.t + 1).await;

        let up_next = service
            .up_next(ctx.user_id, true, None)
            .await
            .expect("up_next");
        assert_eq!(up_next.len(), 1);
        assert_eq!(up_next[0].item_id, s1e2);
    }

    #[tokio::test]
    async fn up_next_skips_missing_files_and_empties_when_none_remain() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2, 3, 4], &[]).await;

        let s1e2 = episode_by_number(&ctx.pool, &season1, 2).await;
        let s1e3 = episode_by_number(&ctx.pool, &season1, 3).await;
        let s1e4 = episode_by_number(&ctx.pool, &season1, 4).await;
        save_state(&ctx, &s1e2, 960.0, true, ctx.t).await;
        mark_missing(&ctx, &s1e3).await;

        let up_next = service
            .up_next(ctx.user_id.clone(), true, None)
            .await
            .expect("up_next");
        assert_eq!(up_next.len(), 1);
        assert_eq!(
            up_next[0].item_id, s1e4,
            "the missing file is skipped, not recommended"
        );

        // Every remaining episode missing → the show contributes nothing.
        mark_missing(&ctx, &s1e4).await;
        let up_next = service
            .up_next(ctx.user_id, true, None)
            .await
            .expect("up_next");
        assert!(up_next.is_empty());
    }

    #[tokio::test]
    async fn up_next_omits_a_show_at_the_end_of_its_sequence() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2], &[]).await;

        let s1e2 = episode_by_number(&ctx.pool, &season1, 2).await;
        save_state(&ctx, &s1e2, 960.0, true, ctx.t).await;

        let up_next = service
            .up_next(ctx.user_id, true, None)
            .await
            .expect("up_next");
        assert!(up_next.is_empty(), "the last episode has no next up");
    }

    #[tokio::test]
    async fn up_next_ignores_movies_and_unlinked_episodes() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());

        let movie = insert_movie_item(&ctx.handle, ctx.t, "up_next_movie").await;
        save_state(&ctx, &movie, 960.0, true, ctx.t).await;

        // An episode with no episode number has no sequence position.
        let (lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1], &[]).await;
        let unlinked = test_support::seed_media_item_with(
            &ctx.handle,
            &lib,
            "/tv/test_show/unlinked.mkv",
            test_support::SeedMediaItemOptions {
                size: 500_000_000,
                mtime: ctx.t,
                season_id: Some(season1),
                episode_number: None,
                album_id: None,
                track_number: None,
                created_at: ctx.t,
                updated_at: ctx.t,
            },
        )
        .await;
        save_state(&ctx, &unlinked.id, 960.0, true, ctx.t).await;

        let up_next = service
            .up_next(ctx.user_id, true, None)
            .await
            .expect("up_next");
        assert!(up_next.is_empty());
    }

    #[tokio::test]
    async fn up_next_orders_by_anchor_recency_and_caps_the_rail() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2], &[]).await;

        // The seed show's anchor is the oldest.
        let first = episode_by_number(&ctx.pool, &season1, 1).await;
        save_state(&ctx, &first, 960.0, true, ctx.t).await;

        // 12 more shows, each finished one second later than the last: 13
        // candidates for a 12-slot rail.
        for index in 0..12 {
            let season = seed_show_in(
                &ctx.handle,
                &lib,
                &format!("Show {index:02}"),
                &[1, 2],
                ctx.t,
            )
            .await;
            let episode = episode_by_number(&ctx.pool, &season, 1).await;
            save_state(&ctx, &episode, 960.0, true, ctx.t + index + 1).await;
        }

        let up_next = service
            .up_next(ctx.user_id, true, None)
            .await
            .expect("up_next");

        assert_eq!(up_next.len(), 12, "the rail is capped at 12 shows");
        assert_eq!(
            up_next[0].show_title, "Show 11",
            "most recently progressed show leads the rail"
        );
        assert!(
            !up_next.iter().any(|entry| entry.show_title == "Test Show"),
            "the oldest anchor drops off the capped rail"
        );
    }

    #[tokio::test]
    async fn up_next_suppresses_episodes_of_restricted_shows() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());

        // Series are rated at the SHOW level — the episodes carry no rating of
        // their own, exactly as the enrichment pipeline writes them.
        let lib =
            test_support::seed_library(&ctx.handle, "RestrictedTV", LibraryType::Tv, "").await;
        let show =
            test_support::seed_tv_show(&ctx.handle, &lib.id, "Adult Show", Some("TV-MA")).await;
        let season = test_support::seed_tv_season(&ctx.handle, &show.id, 1).await;
        let s1e1 = insert_episode(&ctx.handle, lib.id.clone(), season.id.clone(), 1, ctx.t).await;
        let s1e2 = insert_episode(&ctx.handle, lib.id, season.id, 2, ctx.t).await;
        save_state(&ctx, &s1e1, 960.0, true, ctx.t).await;

        let ratings = media_item::find_restriction_ratings(&ctx.pool, s1e2)
            .await
            .expect("ratings")
            .expect("episode exists");
        assert_eq!(ratings.item_rating, None, "episodes carry no own rating");
        assert_eq!(ratings.show_rating.as_deref(), Some("TV-MA"));

        // Unrestricted requests still get the recommendation …
        let unrestricted = service
            .up_next(ctx.user_id.clone(), true, None)
            .await
            .expect("up_next");
        assert_eq!(unrestricted.len(), 1);

        // … and a profile below the show's rating does not, even though the
        // episode's own metadata carries no rating to filter on.
        let restriction = ContentRestriction::from_max_rating("TV-14");
        let up_next = service
            .up_next(ctx.user_id, true, Some(&restriction))
            .await
            .expect("up_next");
        assert!(
            up_next.is_empty(),
            "an episode of a restricted show is suppressed like an ended show"
        );
    }

    #[tokio::test]
    async fn up_next_keeps_the_rail_full_when_the_newest_anchors_are_ungranted() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (granted_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2], &[]).await;

        // The viewer is granted the first library only; the 12 most recently
        // progressed shows all live in a second, revoked library.
        mariner_db::models::user_library::grant(&ctx.handle, ctx.user_id.clone(), granted_lib)
            .await
            .expect("grant");
        let revoked_lib =
            test_support::seed_library(&ctx.handle, "RevokedTV", LibraryType::Tv, "").await;
        let anchor = episode_by_number(&ctx.pool, &season1, 1).await;
        let granted_recommendation = episode_by_number(&ctx.pool, &season1, 2).await;
        save_state(&ctx, &anchor, 960.0, true, ctx.t).await;
        for index in 0..12 {
            let season = seed_show_in(
                &ctx.handle,
                &revoked_lib.id,
                &format!("Revoked {index:02}"),
                &[1, 2],
                ctx.t,
            )
            .await;
            let episode = episode_by_number(&ctx.pool, &season, 1).await;
            save_state(&ctx, &episode, 960.0, true, ctx.t + index + 1).await;
        }

        let up_next = service
            .up_next(ctx.user_id, false, None)
            .await
            .expect("up_next");
        assert_eq!(
            up_next.len(),
            1,
            "the fetch window must be wide enough that revoked grants don't empty the rail"
        );
        assert_eq!(up_next[0].item_id, granted_recommendation);
    }

    #[tokio::test]
    async fn continue_watching_hides_episodes_of_restricted_shows() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());

        let lib =
            test_support::seed_library(&ctx.handle, "RestrictedCW", LibraryType::Tv, "").await;
        let show =
            test_support::seed_tv_show(&ctx.handle, &lib.id, "Adult Show", Some("TV-MA")).await;
        let season = test_support::seed_tv_season(&ctx.handle, &show.id, 1).await;
        let episode = insert_episode(&ctx.handle, lib.id, season.id, 1, ctx.t).await;
        save_state(&ctx, &episode, 100.0, false, ctx.t).await;

        let restriction = ContentRestriction::from_max_rating("TV-14");
        let watching = service
            .continue_watching(ctx.user_id.clone(), true, Some(&restriction))
            .await
            .expect("continue_watching");
        assert!(
            watching.is_empty(),
            "an unrated episode of a restricted show must not be listed"
        );

        let unrestricted = service
            .continue_watching(ctx.user_id, true, None)
            .await
            .expect("continue_watching");
        assert_eq!(unrestricted.len(), 1);
    }

    #[tokio::test]
    async fn up_next_hides_revoked_libraries_from_non_admins() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2], &[]).await;

        mariner_db::models::user_library::grant(&ctx.handle, ctx.user_id.clone(), lib.clone())
            .await
            .expect("grant");
        let s1e1 = episode_by_number(&ctx.pool, &season1, 1).await;
        save_state(&ctx, &s1e1, 960.0, true, ctx.t).await;
        mariner_db::models::user_library::revoke(&ctx.handle, ctx.user_id.clone(), lib)
            .await
            .expect("revoke");

        let hidden = service
            .up_next(ctx.user_id.clone(), false, None)
            .await
            .expect("up_next");
        assert!(hidden.is_empty(), "revoked-library rows must not surface");

        // Admins bypass the grant filter (they manage the library).
        let visible = service
            .up_next(ctx.user_id, true, None)
            .await
            .expect("up_next");
        assert_eq!(visible.len(), 1);
    }

    #[tokio::test]
    async fn update_position_and_get_state_reject_ungranted_library_items() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let lib =
            test_support::seed_library(&ctx.handle, "Ungranted", LibraryType::Movie, "").await;
        let item =
            test_support::seed_media_item(&ctx.handle, &lib.id, "/movies/ungranted.mkv").await;

        // No grant in user_libraries: the item must surface as not found,
        // exactly like a missing item (no existence leak).
        let err = service
            .update_position(
                ctx.user_id.clone(),
                item.id.clone(),
                100.0,
                DURATION,
                false,
                None,
            )
            .await
            .expect_err("ungranted item must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::MediaItemNotFound(_))
        ));

        let err = service
            .get_state(ctx.user_id.clone(), item.id, false, None)
            .await
            .expect_err("ungranted item must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::MediaItemNotFound(_))
        ));
    }

    #[tokio::test]
    async fn continue_watching_hides_rows_for_revoked_libraries() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let lib =
            test_support::seed_library(&ctx.handle, "RevokedLib", LibraryType::Movie, "").await;
        let item = test_support::seed_media_item(&ctx.handle, &lib.id, "/movies/revoked.mkv").await;

        // Grant so the write passes, then revoke: the row still exists in the
        // table but must vanish from continue-watching.
        mariner_db::models::user_library::grant(&ctx.handle, ctx.user_id.clone(), lib.id.clone())
            .await
            .expect("grant");
        service
            .update_position(
                ctx.user_id.clone(),
                item.id.clone(),
                100.0,
                DURATION,
                false,
                None,
            )
            .await
            .expect("granted update");
        mariner_db::models::user_library::revoke(&ctx.handle, ctx.user_id.clone(), lib.id.clone())
            .await
            .expect("revoke");

        let watching = service
            .continue_watching(ctx.user_id, false, None)
            .await
            .expect("continue_watching");
        assert!(
            watching.is_empty(),
            "revoked-library rows must not surface in continue-watching"
        );
    }
}
