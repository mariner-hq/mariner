//! Playback resume: recorded positions, continue-watching, and TV "next up".

use crate::parental::ContentRestriction;
use crate::preferences::{
    COMPLETION_PERCENT, DEFAULT_COMPLETION, DEFAULT_MINIMUM, PreferenceDef, SAVE_PERCENT,
    validate_preference,
};
use crate::services::ServiceError;
use crate::services::access;
use crate::services::parental::{assert_item_viewable, item_is_viewable};
use crate::util;
use crate::{ItemId, UserId};
use mariner_db::models::error::ModelError;
pub use mariner_db::models::media_item::EpisodeDirection;
use mariner_db::models::playback_state::{
    self, CompletionUpdate, PlaybackState, UpsertPlaybackState,
};
use mariner_db::models::{MediaItem, media_item, technical_info, tv_season};
use mariner_db::write_actor::WriteActorHandle;
use sqlx::SqlitePool;
use std::collections::HashSet;

mod launches;
mod sync;
pub use sync::{
    BATCH_LIMIT, PlaybackRevision, PlaybackSync, ProgressSample, SnapshotBatch, SyncOutcome,
    SyncRequest,
};

// Preserve the original public fractions for callers outside this service.
pub const COMPLETION_THRESHOLD: f64 = DEFAULT_COMPLETION as f64 / 100.0;
pub const IGNORE_FLOOR: f64 = DEFAULT_MINIMUM as f64 / 100.0;

struct Thresholds {
    minimum: u8,
    completion: u8,
}

impl Thresholds {
    async fn for_viewer(pool: &SqlitePool, user: &UserId) -> Result<Self, ModelError> {
        let (minimum, completion) = mariner_db::models::profile_preference::pair_for_user(
            pool,
            user,
            SAVE_PERCENT.key,
            COMPLETION_PERCENT.key,
        )
        .await?;
        let percent = |stored: Option<String>, def: &PreferenceDef, fallback: u8| {
            stored
                .and_then(|s| serde_json::from_str(&s).ok())
                .filter(|value| validate_preference(def, value).is_ok())
                .and_then(|value| value.as_u64())
                .and_then(|value| u8::try_from(value).ok())
                .unwrap_or(fallback)
        };
        Ok(Self {
            minimum: percent(minimum, &SAVE_PERCENT, DEFAULT_MINIMUM),
            completion: percent(completion, &COMPLETION_PERCENT, DEFAULT_COMPLETION),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PositionUpdate {
    /// Below the ignore floor: nothing was written, an existing row is untouched.
    BelowFloor,
    Saved(PlaybackState),
}

/// Cards shown on the up-next rail. The repository fetches a wider window
/// ([`playback_state::UP_NEXT_SCAN`]) so revoked grants can't crowd out shows.
pub const UP_NEXT_LIMIT: usize = 12;

/// The episode to play next for a show with at least one finished episode.
/// Carries an id, not a loaded item — the home feed enriches every rail once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpNextRecommendation {
    pub item_id: ItemId,
    pub show_title: String,
    pub season_number: i64,
}

/// Start options for a stream session.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlaybackSessionOptions {
    /// Where playback starts; a resume/seek session records this instead of 0.
    pub position_seconds: f64,
    /// The probed duration — authoritative for the completion threshold.
    pub duration_seconds: f64,
}

#[derive(Clone)]
pub struct PlaybackService {
    launches: launches::Launches,
    pool: SqlitePool,
    write_actor: Option<WriteActorHandle>,
    /// Recent `start_session` mints keyed (user, item). Deduping repeated
    /// stream GETs avoids a WriteActor write. Successful delivery events
    /// are tracked separately because sync reads never mint history.
    recent_mints: RecentMints,
}

/// The `start_session` dedup map: (user, item) → (last mint, position).
type RecentMints = std::sync::Arc<
    tokio::sync::Mutex<std::collections::HashMap<(UserId, ItemId), (std::time::Instant, f64)>>,
>;

/// How long a `start_session` mint dedups repeated GETs for the same item.
pub(super) const MINT_DEDUP_WINDOW: std::time::Duration = std::time::Duration::from_secs(30);
/// A mint differing from the previous one by more than this counts as a seek.
const MINT_POSITION_EPSILON: f64 = 10.0;
/// Upper bound on the dedup map; stale entries are pruned past this.
pub(super) const MAX_MINT_ENTRIES: usize = 512;

pub(crate) struct PartyCheckpoint<'a> {
    pub launch: &'a crate::PlaybackLaunchId,
    pub user: &'a UserId,
    pub item: &'a ItemId,
    pub is_admin: bool,
    pub restriction: Option<&'a ContentRestriction>,
    pub expected: i64,
    pub membership: &'a std::sync::Weak<()>,
    pub anchor: bool,
    pub sample: PlaybackSessionOptions,
}

impl PlaybackService {
    /// Pin the seat's initial revision before the room exposes it to ticks.
    /// A failed checkpoint must never rediscover a newer writer's base.
    pub(crate) async fn party_base(
        &self,
        user: &UserId,
        item: &ItemId,
    ) -> Result<(crate::PlaybackLaunchId, i64), ServiceError> {
        let (launch, sync) = self.register_launch(user, item).await?;
        Ok((launch, sync.revision))
    }

    /// The room clock owns a seat only until a different writer wins. A new
    /// anchor preserves completion, but later ticks follow normal thresholds.
    pub(crate) async fn party_checkpoint(
        &self,
        checkpoint: PartyCheckpoint<'_>,
    ) -> Result<Option<i64>, ServiceError> {
        let PartyCheckpoint {
            launch,
            user,
            item,
            is_admin,
            restriction,
            expected: base,
            membership,
            anchor,
            sample,
        } = checkpoint;
        let media = self
            .item_for_user(user, is_admin, item, restriction)
            .await?;
        // Check *after* observing the base: an already retired seat must not
        // adopt a replacement's revision. Any replacement after this point
        // competes against the fixed base via CAS. Leave saves use their
        // previously owned revision and need no live membership.
        if anchor && membership.upgrade().is_none() {
            return Ok(None);
        }
        let params = if anchor {
            UpsertPlaybackState {
                user_id: user.clone(),
                media_item_id: item.clone(),
                position_seconds: sample.position_seconds,
                duration_seconds: sample.duration_seconds,
                completion: CompletionUpdate::Preserve,
                updated_at: util::now_secs()?,
            }
        } else {
            let Some(params) = self
                .position_update(
                    user,
                    &media,
                    sample.position_seconds,
                    sample.duration_seconds,
                )
                .await?
            else {
                return Ok(Some(base));
            };
            params
        };
        let pair = self.launches.pair(user, item).await;
        let mut order = pair.lock().await;
        let current = playback_state::snapshot(&self.pool, user, item).await?;
        if !order.accepts(launch, base, current.revision) {
            return Ok(None);
        }
        let applied = playback_state::compare_and_set(
            self.wa()?,
            playback_state::PlaybackMutation {
                expected_revision: current.revision,
                receipt: None,
                change: playback_state::PlaybackChange::Save {
                    params,
                    replay: false,
                },
            },
        )
        .await?;
        if applied {
            order.commit(launch, current.revision + 1);
        }
        Ok(applied.then(|| current.revision + 1))
    }

    pub fn new(pool: SqlitePool) -> Self {
        Self {
            launches: Default::default(),
            pool,
            write_actor: None,
            recent_mints: std::sync::Arc::new(tokio::sync::Mutex::new(
                std::collections::HashMap::new(),
            )),
        }
    }

    pub fn with_write_actor(mut self, handle: WriteActorHandle) -> Self {
        self.write_actor = Some(handle);
        self
    }

    fn wa(&self) -> Result<&WriteActorHandle, ServiceError> {
        self.write_actor
            .as_ref()
            .ok_or(ServiceError::WriteActorNotConfigured)
    }

    /// Grant and parental gate: an ungranted or restricted item reports as not
    /// found, so the caller never learns it exists. Returns the fetched item.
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

    /// Record a playback position for a (user, item) pair, upserting the single
    /// row for that pair. Callers report periodically and on pause/stop, never
    /// per frame.
    ///
    /// Thresholds use the probed duration when one exists: a lazy HLS player
    /// reports only its growing transcode window, and trusting it would mark a
    /// 30s-in position of a 2h movie as 95% complete. Invalid values (non-finite
    /// or non-positive duration, negative position) are rejected before any
    /// write, and ungranted or restricted items report as not found.
    pub async fn update_position(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        position_seconds: f64,
        duration_seconds: f64,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<PositionUpdate, ServiceError> {
        let media = self
            .item_for_user(&user_id, is_admin, &media_item_id, restriction)
            .await?;

        let Some(params) = self
            .position_update(&user_id, &media, position_seconds, duration_seconds)
            .await?
        else {
            return Ok(PositionUpdate::BelowFloor);
        };
        let state = playback_state::upsert(&self.pool, self.wa()?, &params).await?;
        tracing::debug!(
            user_id = %user_id,
            item_id = %media_item_id,
            position_seconds = state.position_seconds,
            duration_seconds = state.duration_seconds,
            completed = state.completed,
            "playback position saved"
        );
        Ok(PositionUpdate::Saved(state))
    }

    /// Apply the technical-info freshness rules, including legacy summaries
    /// which predate persisted probe verdicts.
    async fn current_duration(&self, media: &MediaItem) -> Result<Option<f64>, ServiceError> {
        use crate::services::probe_state::{ProbeStatus, effective_probe_status};
        let Some(summary) =
            technical_info::find_optional_by_media_item_id(&self.pool, media.id.clone()).await?
        else {
            return Ok(None);
        };
        let evidence =
            mariner_db::models::probe_state::find_by_media_item_id(&self.pool, media.id.clone())
                .await?;
        let probe = effective_probe_status(
            evidence.as_ref(),
            media.mtime,
            media.size,
            true,
            summary.updated_at >= media.mtime,
        );
        Ok(summary
            .duration_seconds
            .filter(|d| probe.status == ProbeStatus::Ok && d.is_finite() && *d > 0.0))
    }

    async fn position_update(
        &self,
        user_id: &UserId,
        media: &MediaItem,
        position_seconds: f64,
        duration_seconds: f64,
    ) -> Result<Option<UpsertPlaybackState>, ServiceError> {
        // Prefer the probed duration and clamp the position to it, so a stale
        // client can never write position > duration.
        let probed_duration = self.current_duration(media).await?;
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

        let thresholds = Thresholds::for_viewer(&self.pool, user_id).await?;
        if position * 100.0 < f64::from(thresholds.minimum) * effective_duration {
            return Ok(None);
        }

        let completed = position * 100.0 >= f64::from(thresholds.completion) * effective_duration;
        let updated_at = util::now_secs()?;

        Ok(Some(UpsertPlaybackState {
            user_id: user_id.clone(),
            media_item_id: media.id.clone(),
            position_seconds: position,
            duration_seconds: effective_duration,
            completion: CompletionUpdate::Set(completed),
            updated_at,
        }))
    }

    /// The saved resume state for a (user, item) pair, if any. Streaming tasks
    /// call this before playback to tell the player where to resume.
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

    /// Create or reset the playback row when streaming starts.
    ///
    /// Unlike [`update_position`](Self::update_position) this bypasses
    /// [`IGNORE_FLOOR`], so the player's later saves always find a row even at
    /// position 0. Repeated calls reset the position but keep `created_at`.
    /// They also preserve `completed` and `play_count`: only a progress update
    /// past the floor can clear a completed row, so a rewatch abandoned below
    /// the floor stays counted as watched.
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

        // Dedup repeated stream GETs: a fresh mint whose position hasn't moved
        // returns the existing row without a write; a real seek still writes.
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
            // The map lock is released before this read. If the row somehow
            // vanished (raced or failed upsert), fall through and mint.
            if let Some(state) = playback_state::find_by_user_and_item(
                &self.pool,
                user_id.clone(),
                media_item_id.clone(),
            )
            .await?
                && (state.position_seconds - options.position_seconds).abs()
                    <= MINT_POSITION_EPSILON
            {
                // Repeated stream GET at the same anchor: the row already sits
                // there, so return it without a redundant write. A row that
                // moved since the mint falls through to reset it.
                return Ok(state);
            }
        }
        {
            let mut recent = self.recent_mints.lock().await;
            if recent.len() >= MAX_MINT_ENTRIES {
                recent.retain(|_, (at, _)| at.elapsed() < MINT_DEDUP_WINDOW);
            }
            recent.insert(key, (std::time::Instant::now(), options.position_seconds));
            // A burst of fresh mints can pass the retain — evict the oldest.
            if recent.len() > MAX_MINT_ENTRIES
                && let Some(oldest) = recent
                    .iter()
                    .min_by_key(|(_, (at, _))| *at)
                    .map(|(k, _)| k.clone())
            {
                recent.remove(&oldest);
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
                completion: CompletionUpdate::Preserve,
                updated_at,
            },
        )
        .await?;
        Ok(state)
    }

    /// Continue-watching: in-progress rows above the ignore floor, most
    /// recently updated first. Completed rows are excluded (they belong to
    /// up-next), and non-admins only see libraries still granted to them.
    pub async fn continue_watching(
        &self,
        user_id: UserId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Vec<PlaybackState>, ServiceError> {
        let states = playback_state::find_continue_watching(
            &self.pool,
            user_id.clone(),
            playback_state::ProgressFloor::from_percent(
                Thresholds::for_viewer(&self.pool, &user_id).await?.minimum,
            )?,
            restriction,
        )
        .await?;
        if is_admin {
            return Ok(states);
        }
        // A row can outlive its grant (revoked library) — never surface it.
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

    /// One recommendation per show with a finished episode: the first present,
    /// not-already-in-progress episode after the furthest finished one, most
    /// recently progressed show first. The sequence walk happens in the
    /// repository read; this adds the grant filter and the rail's card cap.
    pub async fn up_next(
        &self,
        user_id: UserId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Vec<UpNextRecommendation>, ServiceError> {
        let floor = playback_state::ProgressFloor::from_percent(
            Thresholds::for_viewer(&self.pool, &user_id).await?.minimum,
        )?;
        let rows =
            playback_state::find_up_next(&self.pool, user_id.clone(), floor, restriction).await?;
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

    /// The episode after a completed one: the next in the same season, else the
    /// first of the next season. Completion is the caller's trigger — this reads
    /// only the episode sequence. `None` for non-episodes and the show's last
    /// episode, and for a restricted next episode, which behaves as if the show
    /// had ended so nothing leaks.
    pub async fn next_up(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
    ) -> Result<Option<MediaItem>, ServiceError> {
        self.adjacent_episode(
            user_id,
            media_item_id,
            is_admin,
            restriction,
            EpisodeDirection::Next,
        )
        .await
    }

    /// Resolve a single neighbour before filtering so a restricted episode
    /// stops navigation without revealing anything beyond it.
    pub async fn adjacent_episode(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        is_admin: bool,
        restriction: Option<&ContentRestriction>,
        direction: EpisodeDirection,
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
        let candidate = media_item::adjacent_episode(
            &self.pool,
            &media_item::EpisodePosition {
                show_id: season.show_id,
                season_number: season.season_number,
                episode_number,
            },
            direction,
        )
        .await?;

        if let Some(episode) = candidate {
            if !item_is_viewable(&self.pool, restriction, episode.id.clone()).await? {
                return Ok(None);
            }
            Ok(Some(episode))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ShowId;
    use crate::test_support;
    use mariner_db::models::NewUser;
    use mariner_db::models::library::LibraryType;
    use mariner_db::models::media_item;
    use mariner_db::models::user;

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

    /// Returns (library_id, show_id, season1_id, season2_id).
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
            // Season id in the path keeps (library_id, path) unique.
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

    /// The caller controls the timestamp, keeping ordering assertions deterministic.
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
                completion: CompletionUpdate::Set(completed),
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

    /// Library names are unique, so multi-show tests add shows to one library.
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

    #[tokio::test]
    async fn profile_thresholds_filter_without_rewriting_history_and_apply_on_sync() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let profiles = crate::services::ProfileService::new(ctx.pool.clone())
            .with_write_actor(ctx.handle.clone());
        let user = ctx.user_id;
        let profile = profiles.find_for_user(user.clone()).await.unwrap().id;
        let item = insert_movie_item(&ctx.handle, ctx.t, "thresholds").await;
        let save = async |position| {
            service
                .update_position(user.clone(), item.clone(), position, 100.0, true, None)
                .await
                .unwrap()
        };
        let visible = async || {
            service
                .continue_watching(user.clone(), true, None)
                .await
                .unwrap()
        };
        let set = async |def: PreferenceDef, value: i64| {
            profiles
                .set_preference(profile.clone(), def.key, serde_json::json!(value))
                .await
        };
        for (def, invalid) in [
            (SAVE_PERCENT, -1),
            (SAVE_PERCENT, 26),
            (COMPLETION_PERCENT, 74),
            (COMPLETION_PERCENT, 100),
        ] {
            assert!(set(def, invalid).await.is_err());
        }
        assert!(
            profiles
                .set_preference(profile.clone(), SAVE_PERCENT.key, serde_json::json!(2.5))
                .await
                .is_err()
        );
        set(SAVE_PERCENT, 0).await.unwrap();
        save(0.0).await;
        assert_eq!(visible().await.len(), 1);
        save(12.0).await;
        set(SAVE_PERCENT, 25).await.unwrap();
        assert!(visible().await.is_empty());
        assert_eq!(save(24.99).await, PositionUpdate::BelowFloor);
        profiles
            .reset_preference(profile.clone(), SAVE_PERCENT.key)
            .await
            .unwrap();
        assert_eq!(visible().await[0].position_seconds, 12.0);
        set(SAVE_PERCENT, 25).await.unwrap();
        save(25.0).await;
        assert_eq!(visible().await[0].position_seconds, 25.0);
        save(85.0).await;
        let before = playback_state::snapshot(&ctx.pool, &user, &item)
            .await
            .unwrap();
        let offline = SyncRequest::Progress(
            crate::PlaybackMutationId::new(),
            Some(PlaybackRevision::new(before.revision).unwrap()),
            ProgressSample::new(75.0, 100.0).unwrap(),
        );
        set(COMPLETION_PERCENT, 75).await.unwrap();
        assert_eq!(visible().await[0].position_seconds, 85.0);
        let synced = service
            .reconcile(user.clone(), item.clone(), true, None, Some(offline))
            .await
            .unwrap();
        assert!(synced.state.unwrap().completed);
        set(COMPLETION_PERCENT, 99).await.unwrap();
        assert!(visible().await.is_empty());
        save(98.99).await;
        assert_eq!(visible().await.len(), 1);
        save(99.0).await;
        profiles
            .reset_preference(profile, COMPLETION_PERCENT.key)
            .await
            .unwrap();
        assert_eq!(
            service
                .get_state(user, item, true, None)
                .await
                .unwrap()
                .unwrap()
                .play_count,
            2
        );
    }

    #[tokio::test]
    async fn same_party_clock_uses_each_seats_thresholds() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item = insert_movie_item(&ctx.handle, ctx.t, "party_thresholds").await;
        let other = test_support::seed_user(&ctx.handle, "other", true).await;
        let profiles = crate::services::ProfileService::new(ctx.pool.clone())
            .with_write_actor(ctx.handle.clone());
        let profile = profiles.find_for_user(ctx.user_id.clone()).await.unwrap();
        profiles
            .set_preference(profile.id, COMPLETION_PERCENT.key, serde_json::json!(80))
            .await
            .unwrap();
        for (user, completed) in [(ctx.user_id, true), (other.id, false)] {
            let (launch, initial) = service.register_launch(&user, &item).await.unwrap();
            service
                .party_checkpoint(PartyCheckpoint {
                    launch: &launch,
                    user: &user,
                    item: &item,
                    is_admin: true,
                    restriction: None,
                    expected: initial.revision,
                    membership: &std::sync::Weak::new(),
                    anchor: false,
                    sample: PlaybackSessionOptions {
                        position_seconds: 80.0,
                        duration_seconds: 100.0,
                    },
                })
                .await
                .unwrap();
            assert_eq!(
                service
                    .get_state(user, item.clone(), true, None)
                    .await
                    .unwrap()
                    .unwrap()
                    .completed,
                completed
            );
        }
    }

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
    async fn update_position_at_completion_threshold_flips_completed_and_drops_out_of_continue_watching()
     {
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
    async fn start_session_resets_an_in_progress_row_to_its_anchor() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "restart_progress").await;
        service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                400.0,
                DURATION,
                true,
                None,
            )
            .await
            .expect("progress");
        let restarted = service
            .start_session(
                ctx.user_id.clone(),
                item_id.clone(),
                PlaybackSessionOptions {
                    position_seconds: 0.0,
                    duration_seconds: DURATION,
                },
                true,
                None,
            )
            .await
            .expect("restart");
        assert_eq!(restarted.position_seconds, 0.0);
        assert!(!restarted.completed);
        let snapshot = service
            .reconcile(ctx.user_id, item_id, true, None, None)
            .await
            .unwrap();
        assert_eq!(snapshot.revision, 2);
        assert_eq!(snapshot.state, Some(restarted));
    }

    #[tokio::test]
    async fn repeated_start_session_resets_when_the_row_moved_since_the_mint() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "dedup_moved").await;
        let anchor = PlaybackSessionOptions {
            position_seconds: 0.0,
            duration_seconds: DURATION,
        };
        service
            .start_session(ctx.user_id.clone(), item_id.clone(), anchor, true, None)
            .await
            .expect("first mint");
        service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                400.0,
                DURATION,
                true,
                None,
            )
            .await
            .expect("progress moves the row");

        let restarted = service
            .start_session(ctx.user_id.clone(), item_id, anchor, true, None)
            .await
            .expect("same-anchor re-mint must still reset a moved row");
        assert_eq!(restarted.position_seconds, 0.0);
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

        // Rewatch: progress restarts below the threshold, then completes again.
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

        // An offline rewatch may coalesce directly to a completion without
        // an intermediate progress write. Retrying it must not count twice.
        for expected in [SyncOutcome::Applied, SyncOutcome::Duplicate] {
            let request = SyncRequest::Replay(
                crate::PlaybackMutationId::parse_str("8a28342c-21b9-4ad3-93ca-3bc551016f54")
                    .unwrap(),
                PlaybackRevision::new(4).unwrap(),
                ProgressSample::new(950.0, DURATION).unwrap(),
            );
            let response = service
                .reconcile(
                    ctx.user_id.clone(),
                    item_id.clone(),
                    true,
                    None,
                    Some(request),
                )
                .await
                .unwrap();
            assert_eq!(response.outcome, expected);
            assert_eq!(response.state.unwrap().play_count, 3);
        }

        for expected in [SyncOutcome::Applied, SyncOutcome::Duplicate] {
            let reset = SyncRequest::Reset(
                crate::PlaybackMutationId::parse_str("851ad8f9-049f-492e-a52a-2ef1458b0f23")
                    .unwrap(),
                PlaybackRevision::new(5).unwrap(),
            );
            let response = service
                .reconcile(
                    ctx.user_id.clone(),
                    item_id.clone(),
                    true,
                    None,
                    Some(reset),
                )
                .await
                .unwrap();
            assert_eq!(response.outcome, expected);
            assert_eq!(response.revision, 6);
            assert!(response.state.is_none());
        }
        for expected in [SyncOutcome::Applied, SyncOutcome::Duplicate] {
            let finish = SyncRequest::Progress(
                crate::PlaybackMutationId::parse_str("5d1864ba-8d3c-4c80-a9cf-bb317bcb8f38")
                    .unwrap(),
                Some(PlaybackRevision::new(6).unwrap()),
                ProgressSample::new(950.0, DURATION).unwrap(),
            );
            let response = service
                .reconcile(
                    ctx.user_id.clone(),
                    item_id.clone(),
                    true,
                    None,
                    Some(finish),
                )
                .await
                .unwrap();
            assert_eq!(response.outcome, expected);
            assert_eq!(response.revision, 7);
            assert_eq!(response.state.unwrap().play_count, 4);
        }
    }

    #[tokio::test]
    async fn start_session_preserves_completed_until_progress_crosses_the_floor() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "completed_restart").await;

        // Finish the item once.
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
            .expect("first completion");
        // Restart at 0: the row resets its position but stays completed/counted.
        let restarted = service
            .start_session(
                ctx.user_id.clone(),
                item_id.clone(),
                PlaybackSessionOptions {
                    position_seconds: 0.0,
                    duration_seconds: DURATION,
                },
                true,
                None,
            )
            .await
            .expect("restart session");
        assert_eq!(restarted.position_seconds, 0.0);
        assert!(restarted.completed, "abandoned restart stays watched");
        assert_eq!(restarted.play_count, 1);

        // A report below the floor leaves completion untouched.
        assert_eq!(
            service
                .update_position(
                    ctx.user_id.clone(),
                    item_id.clone(),
                    10.0,
                    DURATION,
                    true,
                    None,
                )
                .await
                .expect("below floor"),
            PositionUpdate::BelowFloor
        );
        let state = service
            .get_state(ctx.user_id.clone(), item_id.clone(), true, None)
            .await
            .expect("state")
            .expect("row");
        assert!(state.completed);
        assert_eq!(state.play_count, 1);

        // Passing the floor turns it into an in-progress rewatch; finishing it
        // increments play_count once.
        let in_progress = match service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                100.0,
                DURATION,
                true,
                None,
            )
            .await
            .expect("rewatch progress")
        {
            PositionUpdate::Saved(state) => state,
            PositionUpdate::BelowFloor => panic!("100s is above the floor"),
        };
        assert!(
            !in_progress.completed,
            "a rewatch past the floor is in progress"
        );
        assert_eq!(in_progress.play_count, 1);

        let rewound = match service
            .update_position(
                ctx.user_id.clone(),
                item_id.clone(),
                950.0,
                DURATION,
                true,
                None,
            )
            .await
            .expect("rewatch completion")
        {
            PositionUpdate::Saved(state) => state,
            PositionUpdate::BelowFloor => panic!("95% is above the floor"),
        };
        assert!(rewound.completed);
        assert_eq!(rewound.play_count, 2);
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

        // One row per (user, item) pair; the latest position wins.
        let watching = service
            .continue_watching(ctx.user_id, true, None)
            .await
            .expect("continue_watching");
        assert_eq!(watching.len(), 1);
        assert_eq!(watching[0].media_item_id, item_id);
        assert_eq!(watching[0].position_seconds, 600.0);
    }

    #[tokio::test]
    async fn watched_detail_is_viewer_scoped_and_excludes_missing_files() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let id = insert_movie_item(&ctx.handle, ctx.t, "partial").await;
        service
            .update_position(ctx.user_id.clone(), id.clone(), 50.0, 100.0, true, None)
            .await
            .unwrap();
        let item = media_item::find_by_id(&ctx.pool, id.clone()).await.unwrap();
        let current = service
            .watched_detail(&ctx.user_id, &item)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(current.state.unwrap().position_seconds, 50.0);
        let other = test_support::seed_user(&ctx.handle, "other", true).await;
        let unseen = service
            .watched_detail(&other.id, &item)
            .await
            .unwrap()
            .unwrap();
        assert!(unseen.state.is_none());
        assert_eq!(unseen.revision, 0);
        mark_missing(&ctx, &id).await;
        let missing = media_item::find_by_id(&ctx.pool, id).await.unwrap();
        assert!(
            service
                .watched_detail(&ctx.user_id, &missing)
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn stale_probe_never_credits_or_clamps_a_replaced_file() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item = insert_movie_item(&ctx.handle, ctx.t, "changed").await;
        technical_info::store_probe_result(
            &ctx.pool,
            &ctx.handle,
            item.clone(),
            &mariner_media::probe::ProbedTechnicalInfo {
                duration_seconds: Some(50.0),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        media_item::update_size_mtime(
            &ctx.pool,
            &ctx.handle,
            &media_item::UpdateSizeMtime {
                id: item.clone(),
                size: 2_000,
                mtime: ctx.t,
            },
        )
        .await
        .unwrap();
        let watched = service
            .reconcile(
                ctx.user_id.clone(),
                item.clone(),
                true,
                None,
                Some(SyncRequest::Watched(
                    crate::PlaybackMutationId::new(),
                    PlaybackRevision::new(0).unwrap(),
                )),
            )
            .await
            .unwrap();
        let PositionUpdate::Saved(progress) = service
            .update_position(ctx.user_id, item, 60.0, 200.0, true, None)
            .await
            .unwrap()
        else {
            panic!("expected saved position")
        };
        assert_eq!(
            (
                watched.state.unwrap().duration_seconds,
                progress.position_seconds,
                progress.duration_seconds,
                progress.completed
            ),
            (0.0, 60.0, 200.0, false)
        );
    }

    #[tokio::test]
    async fn update_position_uses_probed_duration_not_the_client_value() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item_id = insert_movie_item(&ctx.handle, ctx.t, "probed").await;

        // Probed duration is 5,000s but the lazy HLS player reports its ~30s
        // transcode window; 40s must stay below the floor, not read as 95%.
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

        // A position beyond the probed duration is clamped, and the row stores it.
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

    #[tokio::test]
    async fn continue_watching_excludes_missing_items_and_restores_them() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let item = insert_movie_item(&ctx.handle, ctx.t, "cw_missing").await;
        save_state(&ctx, &item, 100.0, false, ctx.t).await;

        let watching = service
            .continue_watching(ctx.user_id.clone(), true, None)
            .await
            .expect("continue_watching");
        assert_eq!(watching.len(), 1);

        mark_missing(&ctx, &item).await;
        let watching = service
            .continue_watching(ctx.user_id.clone(), true, None)
            .await
            .expect("continue_watching with missing item");
        assert!(
            watching.is_empty(),
            "missing items must not remain in continue-watching"
        );

        media_item::clear_missing_batch(&ctx.handle, std::slice::from_ref(&item))
            .await
            .expect("clear missing");
        let watching = service
            .continue_watching(ctx.user_id, true, None)
            .await
            .expect("continue_watching after reappearance");
        assert_eq!(
            watching.len(),
            1,
            "the playback row survives and returns when the file reappears"
        );
    }

    #[tokio::test]
    async fn up_next_keeps_recommending_when_the_finished_anchor_is_missing() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2], &[]).await;

        let s1e1 = episode_by_number(&ctx.pool, &season1, 1).await;
        let s1e2 = episode_by_number(&ctx.pool, &season1, 2).await;
        save_state(&ctx, &s1e1, 960.0, true, ctx.t).await;
        mark_missing(&ctx, &s1e1).await;

        let up_next = service
            .up_next(ctx.user_id, true, None)
            .await
            .expect("up_next");
        assert_eq!(up_next.len(), 1);
        assert_eq!(
            up_next[0].item_id, s1e2,
            "a missing finished episode is still valid watch history"
        );
    }

    #[tokio::test]
    async fn next_up_skips_missing_following_episodes() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2, 3], &[]).await;

        let s1e1 = episode_by_number(&ctx.pool, &season1, 1).await;
        let s1e2 = episode_by_number(&ctx.pool, &season1, 2).await;
        let s1e3 = episode_by_number(&ctx.pool, &season1, 3).await;
        mark_missing(&ctx, &s1e2).await;

        let next = service
            .next_up(ctx.user_id.clone(), s1e1.clone(), true, None)
            .await
            .expect("next_up")
            .expect("a present following episode exists");
        assert_eq!(next.id, s1e3, "a missing episode must be skipped");

        mark_missing(&ctx, &s1e3).await;
        let next = service
            .next_up(ctx.user_id, s1e1, true, None)
            .await
            .expect("next_up");
        assert!(
            next.is_none(),
            "no present episodes remain after the anchor"
        );
    }

    #[tokio::test]
    async fn both_directions_skip_unnumbered_files_and_unavailable_seasons() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone());
        let (lib, show, first, second) = seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1], &[1]).await;
        let third = test_support::seed_tv_season(&ctx.handle, &show, 3).await;
        insert_episode(&ctx.handle, lib.clone(), third.id.clone(), 1, ctx.t).await;
        for season in [&second, &third.id] {
            test_support::seed_media_item_with(
                &ctx.handle,
                &lib,
                &format!("/tv/{season}/extra.mkv"),
                test_support::SeedMediaItemOptions {
                    season_id: Some(season.clone()),
                    ..Default::default()
                },
            )
            .await;
        }
        let start = episode_by_number(&ctx.pool, &first, 1).await;
        let middle = episode_by_number(&ctx.pool, &second, 1).await;
        let end = episode_by_number(&ctx.pool, &third.id, 1).await;
        mark_missing(&ctx, &middle).await;
        let next = service
            .next_up(ctx.user_id.clone(), start.clone(), true, None)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(next.id, end);
        let previous = service
            .adjacent_episode(ctx.user_id, end, true, None, EpisodeDirection::Previous)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(previous.id, start);
    }

    #[tokio::test]
    async fn previous_crosses_seasons_skipping_missing_files() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone());
        let (_, _, first, second) = seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2, 3], &[1]).await;
        let current = episode_by_number(&ctx.pool, &second, 1).await;
        mark_missing(&ctx, &episode_by_number(&ctx.pool, &first, 3).await).await;
        let previous = service
            .adjacent_episode(ctx.user_id, current, true, None, EpisodeDirection::Previous)
            .await
            .expect("lookup")
            .expect("previous episode");
        assert_eq!(previous.season_id, Some(first));
        assert_eq!(previous.episode_number, Some(2));
    }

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

        // The only season-1 episode, so next up falls back to season 2's first.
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

        // S1E2 finished first, S1E1 later: the recommendation follows the
        // furthest finished position, never the most recent write.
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
    async fn reset_removes_up_next_anchor_but_not_plays_across_restart_and_stream_start() {
        let mut ctx = setup().await;
        let (_, _, season, _) = seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2], &[]).await;
        let episode = episode_by_number(&ctx.pool, &season, 1).await;
        save_state(&ctx, &episode, 960.0, true, ctx.t).await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        assert_eq!(
            service
                .up_next(ctx.user_id.clone(), true, None)
                .await
                .unwrap()
                .len(),
            1
        );
        let reset = || {
            Some(SyncRequest::Reset(
                crate::PlaybackMutationId::parse_str("2554d09a-84fa-4a2b-8c29-82c054ff03bd")
                    .unwrap(),
                PlaybackRevision::new(1).unwrap(),
            ))
        };
        let response = service
            .reconcile(ctx.user_id.clone(), episode.clone(), true, None, reset())
            .await
            .unwrap();
        assert!(response.state.is_none());
        ctx._db.shutdown().await;
        let path = ctx._db.db_path();
        let pool = mariner_db::db::init_pool(&path).await.unwrap();
        let (actor, handle) = mariner_db::write_actor::WriteActor::new(&path)
            .await
            .unwrap();
        let task = actor.spawn();
        let service = PlaybackService::new(pool.clone()).with_write_actor(handle.clone());
        let retry = service
            .reconcile(ctx.user_id.clone(), episode.clone(), true, None, reset())
            .await
            .unwrap();
        assert_eq!(retry.outcome, SyncOutcome::Duplicate);
        assert!(retry.state.is_none());
        assert!(
            service
                .up_next(ctx.user_id.clone(), true, None)
                .await
                .unwrap()
                .is_empty()
        );
        let before = playback_state::stats_for_user(&pool, ctx.user_id.clone())
            .await
            .unwrap();
        assert_eq!(before.total_plays, 1);
        let started = service
            .start_session(
                ctx.user_id.clone(),
                episode.clone(),
                PlaybackSessionOptions {
                    position_seconds: 0.0,
                    duration_seconds: 2000.0,
                },
                true,
                None,
            )
            .await
            .unwrap();
        assert!(!started.completed);
        assert_eq!(started.play_count, 1);
        assert_eq!(
            playback_state::stats_for_user(&pool, ctx.user_id.clone())
                .await
                .unwrap(),
            before
        );
        service
            .update_position(ctx.user_id.clone(), episode, 1950.0, 2000.0, true, None)
            .await
            .unwrap();
        let after = playback_state::stats_for_user(&pool, ctx.user_id)
            .await
            .unwrap();
        assert_eq!(after.total_plays, 2);
        assert_eq!(
            after.total_watched_seconds,
            before.total_watched_seconds + 2000
        );
        handle.shutdown();
        task.await.unwrap();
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
    async fn every_profile_minimum_agrees_at_the_boundary_on_both_home_rails() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let profiles = crate::services::ProfileService::new(ctx.pool.clone())
            .with_write_actor(ctx.handle.clone());
        let profile = profiles.find_for_user(ctx.user_id.clone()).await.unwrap();
        let (_, _, season, _) = seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2], &[]).await;
        let anchor = episode_by_number(&ctx.pool, &season, 1).await;
        let next = episode_by_number(&ctx.pool, &season, 2).await;
        save_state(&ctx, &anchor, 960.0, true, ctx.t).await;
        for minimum in 0..=25 {
            profiles
                .set_preference(
                    profile.id.clone(),
                    SAVE_PERCENT.key,
                    serde_json::json!(minimum),
                )
                .await
                .unwrap();
            let position = f64::from(minimum);
            let update = service
                .update_position(
                    ctx.user_id.clone(),
                    next.clone(),
                    position,
                    100.0,
                    true,
                    None,
                )
                .await
                .unwrap();
            assert!(
                matches!(update, PositionUpdate::Saved(_)),
                "minimum {minimum}%"
            );
            let watching = service
                .continue_watching(ctx.user_id.clone(), true, None)
                .await
                .unwrap();
            assert_eq!(watching.len(), 1, "minimum {minimum}%");
            assert_eq!(watching[0].media_item_id, next);
            assert_eq!(watching[0].position_seconds, position);
            assert!(
                service
                    .up_next(ctx.user_id.clone(), true, None)
                    .await
                    .unwrap()
                    .is_empty(),
                "minimum {minimum}%"
            );
        }
    }

    #[tokio::test]
    async fn up_next_skips_a_show_whose_next_episode_is_already_in_progress() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2, 3], &[]).await;

        // S1E2 is mid-episode, so the show must not be offered again as up next.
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

    #[tokio::test]
    async fn up_next_still_recommends_an_episode_opened_below_the_floor() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let (_lib, _show, season1, _season2) =
            seed_tv(&ctx.pool, &ctx.handle, ctx.t, &[1, 2], &[]).await;

        // S1E2 merely opened at 0s: below the floor, so the show stays in up next.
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

        // 12 more shows finished a second apart: 13 candidates for a 12-slot rail.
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

        // Series are rated at the show level, so episodes carry no own rating.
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

        let unrestricted = service
            .up_next(ctx.user_id.clone(), true, None)
            .await
            .expect("up_next");
        assert_eq!(unrestricted.len(), 1);

        // A profile below the show's rating gets nothing, though the episode
        // itself has no rating to filter on.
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

        // Only the first library is granted; the 12 newest shows are revoked.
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
    async fn sync_receipt_survives_restart_and_is_scoped_to_the_viewer() {
        let mut ctx = setup().await;
        let item = insert_movie_item(&ctx.handle, ctx.t, "restart_sync").await;
        let other = test_support::seed_user(&ctx.handle, "second", true).await;
        let request = || {
            Some(SyncRequest::Progress(
                crate::PlaybackMutationId::parse_str("cf088396-c393-49ef-a278-bf072c34974c")
                    .unwrap(),
                Some(PlaybackRevision::new(0).unwrap()),
                ProgressSample::new(95.0, 100.0).unwrap(),
            ))
        };
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let result = service
            .reconcile(ctx.user_id.clone(), item.clone(), true, None, request())
            .await
            .unwrap();
        assert_eq!(result.outcome, SyncOutcome::Applied);
        let unseen = service
            .reconcile(other.id, item.clone(), true, None, None)
            .await
            .unwrap();
        assert_eq!(unseen.revision, 0);
        assert!(unseen.state.is_none());
        ctx._db.shutdown().await;
        let pool = mariner_db::db::init_pool(&ctx._db.db_path()).await.unwrap();
        // A lost response must be recoverable from disk alone.
        let retry = PlaybackService::new(pool)
            .reconcile(ctx.user_id, item, true, None, request())
            .await
            .unwrap();
        assert_eq!(retry.outcome, SyncOutcome::Duplicate);
        assert_eq!(retry.revision, 1);
        assert_eq!(retry.state.unwrap().play_count, 1);
    }

    #[tokio::test]
    async fn update_position_and_get_state_reject_ungranted_library_items() {
        let ctx = setup().await;
        let service = PlaybackService::new(ctx.pool.clone()).with_write_actor(ctx.handle.clone());
        let lib =
            test_support::seed_library(&ctx.handle, "Ungranted", LibraryType::Movie, "").await;
        let item =
            test_support::seed_media_item(&ctx.handle, &lib.id, "/movies/ungranted.mkv").await;

        // No grant: the item surfaces as not found, exactly like a missing item.
        assert!(matches!(
            service
                .reconcile(ctx.user_id.clone(), item.id.clone(), false, None, None)
                .await,
            Err(ServiceError::Repository(ModelError::MediaItemNotFound(_)))
        ));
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

        // Grant so the write passes, then revoke: the row exists but must vanish.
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
