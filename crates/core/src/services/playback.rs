//! Playback service — where a user left off (MAR-025).
//!
//! One business capability (ADR-027): record resume positions, surface
//! continue-watching, and resolve TV "next up". Streaming tasks (MAR-027
//! onward) call [`PlaybackService::update_position`] from the player, and
//! read [`PlaybackService::get_state`] before starting a stream.

use crate::domain::{ItemId, UserId};
use crate::models::error::ModelError;
use crate::models::playback_state::{self, PlaybackState, UpsertPlaybackState};
use crate::models::user::{self, User};
use crate::models::{media_item, tv_season, MediaItem, NewUser};
use crate::parental::ContentRestriction;
use crate::services::parental::{assert_item_viewable, item_is_viewable};
use crate::services::ServiceError;
use crate::util;
use crate::write_actor::WriteActorHandle;
use sqlx::SqlitePool;

/// A position update at or above this fraction of the item's duration marks
/// it `completed` (MAR-025) — mirrors the industry-standard credits-skipping
/// convention rather than requiring 100%.
pub const COMPLETION_THRESHOLD: f64 = 0.95;

/// A position update below this fraction of the item's duration creates no
/// resume row at all (MAR-025) — prevents accidental brief opens from
/// cluttering continue-watching.
pub const IGNORE_FLOOR: f64 = 0.05;

/// Username of the single default owner account (MAR-025 design decision:
/// `user_id` is populated with one owner account created at first run until
/// MAR-033/034 introduce real accounts). The schema does not change when
/// multi-user lands — only the number of distinct `user_id` values does.
pub const OWNER_USERNAME: &str = "owner";

/// Placeholder Argon2id PHC-format hash for the owner account.
///
/// The `users.password_hash` column is NOT NULL, but login does not exist
/// yet (MAR-033). This string is well-formed PHC but is not a valid Argon2id
/// digest — it can never authenticate. Real password hashing lands with
/// MAR-033; MAR-025 only needs a stable user row to attach playback state
/// to.
const OWNER_PLACEHOLDER_HASH: &str = "$argon2id$v=19$m=65536,t=3,p=4$c29tZXNhbHQ$c29tZWhhc2g";

/// Outcome of a position update (MAR-025).
#[derive(Debug, Clone, PartialEq)]
pub enum PositionUpdate {
    /// The update was below the ignore floor — no row was created and any
    /// existing row was left untouched.
    BelowFloor,
    /// The row was upserted, in-progress or flipped to completed.
    Saved(PlaybackState),
}

/// Playback resume capability: positions, continue-watching, and TV
/// "next up" (ADR-027).
#[derive(Clone)]
pub struct PlaybackService {
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
}

impl PlaybackService {
    /// Create a playback service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            write_actor: None,
        }
    }

    /// Attach a WriteActor handle.
    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> &WriteActorHandle {
        self.write_actor.as_ref().expect("write_actor not set")
    }

    /// Ensure the single default owner account exists, creating it on first
    /// run (MAR-025). Idempotent — repeated calls return the same row.
    ///
    /// Lives here rather than on a user service because no user service
    /// exists yet; the owner account exists today solely so playback state
    /// has a stable `user_id` to attach to. MAR-033 replaces this.
    pub async fn ensure_default_owner(&self) -> Result<User, ServiceError> {
        match user::find_by_username(&self.pool, OWNER_USERNAME).await {
            Ok(existing) => Ok(existing),
            Err(ModelError::UserNotFound(_)) => {
                let now = util::now_secs()?;
                let owner = user::insert(
                    self.wa(),
                    &NewUser {
                        username: OWNER_USERNAME.to_owned(),
                        password_hash: OWNER_PLACEHOLDER_HASH.to_owned(),
                        display_name: Some("Default Owner".to_owned()),
                        is_admin: true,
                        created_at: now,
                        updated_at: now,
                    },
                )
                .await?;
                Ok(owner)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Record a playback position for a (user, item) pair (MAR-025).
    ///
    /// Applies the ignore floor and completion threshold:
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
    /// Rejects a non-positive duration or a negative position (client
    /// errors) before any write. A `restriction` (MAR-034) reports restricted
    /// items as not found.
    pub async fn update_position(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        position_seconds: f64,
        duration_seconds: f64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PositionUpdate, ServiceError> {
        assert_item_viewable(&self.pool, restriction, media_item_id.clone()).await?;

        if !duration_seconds.is_finite() {
            return Err(ModelError::InvalidModel("duration must be finite").into());
        }
        if duration_seconds <= 0.0 {
            return Err(ModelError::InvalidModel("duration must be positive").into());
        }
        if !position_seconds.is_finite() {
            return Err(ModelError::InvalidModel("position must be finite").into());
        }
        if position_seconds < 0.0 {
            return Err(ModelError::InvalidModel("position must be non-negative").into());
        }

        if position_seconds < IGNORE_FLOOR * duration_seconds {
            return Ok(PositionUpdate::BelowFloor);
        }

        let completed = position_seconds >= COMPLETION_THRESHOLD * duration_seconds;
        let updated_at = util::now_secs()?;

        let state = playback_state::upsert(
            &self.pool,
            self.wa(),
            &UpsertPlaybackState {
                user_id: user_id.clone(),
                media_item_id: media_item_id.clone(),
                position_seconds,
                duration_seconds,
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
            position_seconds = position_seconds,
            duration_seconds = duration_seconds,
            completed = completed,
            "playback position saved"
        );

        Ok(PositionUpdate::Saved(state))
    }

    /// Fetch the saved resume state for a (user, item) pair, if any.
    ///
    /// Streaming tasks call this before playback to tell the player where
    /// to resume (MAR-027). A `restriction` (MAR-034) reports restricted
    /// items as not found.
    pub async fn get_state(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Option<PlaybackState>, ServiceError> {
        assert_item_viewable(&self.pool, restriction, media_item_id.clone()).await?;
        Ok(playback_state::find_by_user_and_item(&self.pool, user_id, media_item_id).await?)
    }

    /// Create or reset a playback session when streaming starts (MAR-027).
    ///
    /// Unlike [`update_position`](Self::update_position), this bypasses the
    /// [`IGNORE_FLOOR`] — the streaming endpoint must create a session row
    /// even at position=0 so the player's subsequent `update_position` calls
    /// find an existing row to update.
    ///
    /// Repeated calls reset the position to 0 (upsert on the (user, item)
    /// pair; `created_at` is preserved from the first call). A `restriction`
    /// (MAR-034) reports restricted items as not found.
    pub async fn start_session(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        duration_seconds: f64,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PlaybackState, ServiceError> {
        assert_item_viewable(&self.pool, restriction, media_item_id.clone()).await?;
        let updated_at = util::now_secs()?;
        let state = playback_state::upsert(
            &self.pool,
            self.wa(),
            &UpsertPlaybackState {
                user_id,
                media_item_id,
                position_seconds: 0.0,
                duration_seconds,
                completed: false,
                updated_at,
            },
        )
        .await?;
        Ok(state)
    }

    /// Continue-watching: in-progress rows with a position at or above the
    /// 5% ignore floor, most recently updated first (MAR-025).
    ///
    /// Completed rows are excluded — they live on the "next up" surface
    /// instead, which is distinct. `restriction` (MAR-034) excludes
    /// restricted items at the query layer.
    pub async fn continue_watching(
        &self,
        user_id: UserId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Vec<PlaybackState>, ServiceError> {
        Ok(
            playback_state::find_continue_watching(&self.pool, user_id, IGNORE_FLOOR, restriction)
                .await?,
        )
    }

    /// Resolve the "next up" episode after a completed episode (MAR-025).
    ///
    /// TV only: the next episode in the same season, falling back to the
    /// first episode of the next season. Returns `None` for non-episodes
    /// (movies/music) and when the episode is the last of its show.
    ///
    /// Playback completion is the caller's trigger — this method resolves
    /// the episode sequence and does not itself read `playback_state` (the
    /// completion check is a separate [`PlaybackService::get_state`] call
    /// by the caller). A `restriction` (MAR-034) reports a restricted
    /// starting item as not found and suppresses a restricted next episode
    /// (returns `None`, as if the show had ended).
    pub async fn next_up(
        &self,
        media_item_id: ItemId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Option<MediaItem>, ServiceError> {
        assert_item_viewable(&self.pool, restriction, media_item_id.clone()).await?;
        let item = media_item::find_by_id(&self.pool, media_item_id).await?;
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
    use crate::domain::ShowId;
    use crate::models::library::LibraryType;
    use crate::models::media_item::{self, NewMediaItem};
    use crate::models::tv_season::NewTvSeason;
    use crate::models::tv_show::NewTvShow;
    use crate::test_support;

    const DURATION: f64 = 1000.0;

    struct TestContext {
        #[allow(dead_code)]
        _db: test_support::TestDb,
        pool: sqlx::SqlitePool,
        #[allow(dead_code)]
        handle: crate::write_actor::WriteActorHandle,
        user_id: UserId,
        t: i64,
    }

    async fn insert_user(
        handle: &crate::write_actor::WriteActorHandle,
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
        handle: &crate::write_actor::WriteActorHandle,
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

        media_item::insert(
            handle,
            &NewMediaItem::builder()
                .library_id(lib.id)
                .path(format!("/movies/{suffix}.mkv"))
                .size(1_000_000_000)
                .mtime(t)
                .season_id(None)
                .episode_number(None)
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert movie")
        .id
    }

    /// Seed a TV library with one show, two seasons, and the given episodes
    /// per season. Returns (library_id, show_id, season1_id, season2_id).
    async fn seed_tv(
        _pool: &sqlx::SqlitePool,
        handle: &crate::write_actor::WriteActorHandle,
        t: i64,
        season1_episodes: &[i64],
        season2_episodes: &[i64],
    ) -> (
        crate::domain::LibraryId,
        ShowId,
        crate::domain::SeasonId,
        crate::domain::SeasonId,
    ) {
        let lib = test_support::seed_library(handle, "TVLib", LibraryType::Tv, "").await;

        let show = test_support::insert_tv_show(
            handle,
            &NewTvShow {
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

        let season1 = test_support::insert_tv_season(
            handle,
            &NewTvSeason {
                show_id: show.id.clone(),
                season_number: 1,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season 1");

        let season2 = test_support::insert_tv_season(
            handle,
            &NewTvSeason {
                show_id: show.id.clone(),
                season_number: 2,
                provider_id: None,
                created_at: t,
                updated_at: t,
            },
        )
        .await
        .expect("insert season 2");

        for &ep in season1_episodes {
            insert_episode(handle, lib.id.clone(), season1.id.clone(), ep, t).await;
        }
        for &ep in season2_episodes {
            insert_episode(handle, lib.id.clone(), season2.id.clone(), ep, t).await;
        }

        (lib.id, show.id, season1.id, season2.id)
    }

    async fn insert_episode(
        handle: &crate::write_actor::WriteActorHandle,
        library_id: crate::domain::LibraryId,
        season_id: crate::domain::SeasonId,
        episode_number: i64,
        t: i64,
    ) -> ItemId {
        media_item::insert(
            handle,
            &NewMediaItem::builder()
                .library_id(library_id)
                // season id in the path keeps rows unique across seasons
                // (UNIQUE(library_id, path)).
                .path(format!(
                    "/tv/test_show/s{}e{episode_number:02}.mkv",
                    season_id
                ))
                .size(500_000_000)
                .mtime(t)
                .season_id(Some(season_id))
                .episode_number(Some(episode_number))
                .album_id(None)
                .track_number(None)
                .created_at(t)
                .updated_at(t)
                .build()
                .expect("valid NewMediaItem"),
        )
        .await
        .expect("insert episode")
        .id
    }

    // -------------------------------------------------------------------
    // Default owner account
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn ensure_default_owner_creates_owner_on_first_run() {
        let db = test_support::test_db().await;
        let service = PlaybackService::new(db.pool).with_write_actor(db.handle);

        let owner = service.ensure_default_owner().await.expect("ensure owner");

        assert_eq!(owner.username, OWNER_USERNAME);
        assert!(owner.is_admin, "the single owner is an admin until MAR-034");
    }

    #[tokio::test]
    async fn ensure_default_owner_is_idempotent() {
        let db = test_support::test_db().await;
        let service = PlaybackService::new(db.pool).with_write_actor(db.handle);

        let first = service.ensure_default_owner().await.expect("first run");
        let second = service.ensure_default_owner().await.expect("second run");

        assert_eq!(first.id, second.id, "must not create a duplicate owner");
    }

    // -------------------------------------------------------------------
    // Position updates and thresholds (MAR-025)
    // -------------------------------------------------------------------

    #[tokio::test]
    async fn update_position_below_ignore_floor_creates_no_row() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "floor").await;

        // 4% of 1000s = 40s — below the 5% floor.
        let outcome = service
            .update_position(ctx.user_id.clone(), item_id.clone(), 40.0, DURATION, None)
            .await
            .expect("update_position");

        assert_eq!(outcome, PositionUpdate::BelowFloor);
        let state = service
            .get_state(ctx.user_id, item_id, None)
            .await
            .expect("get_state");
        assert!(state.is_none(), "below-floor update must create no row");
    }

    #[tokio::test]
    async fn update_position_at_ignore_floor_creates_row() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "floor_edge").await;

        // Exactly 5% of 1000s = 50s — at/above the floor creates a row.
        let outcome = service
            .update_position(ctx.user_id, item_id, 50.0, DURATION, None)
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
            .update_position(ctx.user_id, item_id, 500.0, DURATION, None)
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
            .update_position(ctx.user_id.clone(), item_id, 950.0, DURATION, None)
            .await
            .expect("update_position");

        let state = match outcome {
            PositionUpdate::Saved(state) => state,
            PositionUpdate::BelowFloor => panic!("95% is above the floor"),
        };
        assert!(state.completed, "95% must flip completed to true");

        // Completed rows drop out of continue-watching.
        let watching = service
            .continue_watching(ctx.user_id, None)
            .await
            .expect("continue_watching");
        assert!(
            watching.is_empty(),
            "completed item must not appear in continue-watching"
        );
    }

    #[tokio::test]
    async fn update_position_upserts_a_single_row() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "single_row").await;

        service
            .update_position(ctx.user_id.clone(), item_id.clone(), 100.0, DURATION, None)
            .await
            .expect("first update");
        service
            .update_position(ctx.user_id.clone(), item_id.clone(), 600.0, DURATION, None)
            .await
            .expect("second update");

        // One row per (user, item) pair — latest position wins.
        let watching = service
            .continue_watching(ctx.user_id, None)
            .await
            .expect("continue_watching");
        assert_eq!(watching.len(), 1);
        assert_eq!(watching[0].media_item_id, item_id);
        assert_eq!(watching[0].position_seconds, 600.0);
    }

    #[tokio::test]
    async fn update_position_rejects_non_finite_duration() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "bad_duration_nan").await;

        let err = service
            .update_position(ctx.user_id.clone(), item_id.clone(), 100.0, f64::NAN, None)
            .await
            .expect_err("NaN duration must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidModel(_))
        ));

        let err = service
            .update_position(ctx.user_id, item_id, 100.0, f64::INFINITY, None)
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
            .update_position(ctx.user_id.clone(), item_id.clone(), 100.0, 0.0, None)
            .await
            .expect_err("zero duration must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidModel(_))
        ));

        let err = service
            .update_position(ctx.user_id, item_id, 100.0, -1.0, None)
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
                None,
            )
            .await
            .expect_err("NaN position must be rejected");
        assert!(matches!(
            err,
            ServiceError::Repository(ModelError::InvalidModel(_))
        ));

        let err = service
            .update_position(ctx.user_id, item_id, f64::INFINITY, DURATION, None)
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
            .update_position(ctx.user_id, item_id, -5.0, DURATION, None)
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
            .update_position(ctx.user_id.clone(), item_id.clone(), 300.5, DURATION, None)
            .await
            .expect("update_position");

        let state = service
            .get_state(ctx.user_id, item_id, None)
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
            .update_position(ctx.user_id.clone(), item_a.clone(), 100.0, DURATION, None)
            .await
            .expect("update A");
        service
            .update_position(ctx.user_id.clone(), item_b.clone(), 40.0, DURATION, None)
            .await
            .expect("update B");

        let watching = service
            .continue_watching(ctx.user_id, None)
            .await
            .expect("continue_watching");
        assert_eq!(watching.len(), 1);
        assert_eq!(watching[0].media_item_id, item_a);
    }

    // -------------------------------------------------------------------
    // Next up (MAR-025) — TV only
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
            .next_up(s1e2.id, None)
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
            .next_up(s1e1, None)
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

        let next = service.next_up(s1e1, None).await.expect("next_up");
        assert!(next.is_none(), "last episode of the show has no next up");
    }

    #[tokio::test]
    async fn next_up_returns_none_for_movie() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "movie").await;

        let next = service.next_up(item_id, None).await.expect("next_up");
        assert!(next.is_none(), "movies have no episode sequence");
    }
}
