//! HLS session lifecycle primitives — the pure, testable core of the
//! streaming-session hardening (R3).
//!
//! [`super`] owns the async orchestration; this module owns the decisions:
//!
//! - [`SessionShareKey`] — the identity a producer is shared under
//!   (`item_id`, source mtime/size, start position, ladder, audio mode,
//!   output codec). Two starts that resolve to the same key attach to ONE
//!   ffmpeg producer instead of spawning a second one (R3c).
//! - [`ReaderTable`] — per-session reader attendance. The last reader leaving
//!   starts a short grace clock; the session task cancels the producer once
//!   that grace lapses and no reader re-attached (R3a).
//! - [`SourceIdentity`] — the source's mtime/size fingerprint. A session
//!   whose source changed (or vanished) is failed instead of encoding stale
//!   bytes (R3d).

use crate::{ItemId, PartyId};
use mariner_media::hardware::OutputCodec;
use mariner_media::hls::{HlsAudioMode, RenditionTier};
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// The identity of the source file a session was minted against.
///
/// mtime + size is the same anchor key the remux cache uses: a
/// replaced/resized file is a different source, never a silent continuation
/// of the old transcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SourceIdentity {
    /// Source modification time in milliseconds since the Unix epoch.
    pub(crate) modified_ms: i64,
    /// Source length in bytes.
    pub(crate) size: u64,
}

impl SourceIdentity {
    /// Build the fingerprint from a stat result. A missing/unreadable mtime
    /// maps to `0` (the size still distinguishes most rewrites).
    pub(crate) fn from_metadata(meta: &std::fs::Metadata) -> Self {
        let modified_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
            .unwrap_or(0);
        Self {
            modified_ms,
            size: meta.len(),
        }
    }

    /// Stat `path` and build its fingerprint. `None` when the source is gone
    /// or unstattable — a session must never start against a missing file.
    pub(crate) async fn read(path: &Path) -> Option<Self> {
        tokio::fs::metadata(path)
            .await
            .ok()
            .map(|meta| Self::from_metadata(&meta))
    }

    /// Whether `path` still carries this exact fingerprint. A missing file
    /// (removed while playing) does not match.
    pub(crate) async fn still_matches(&self, path: &Path) -> bool {
        Self::read(path)
            .await
            .is_some_and(|current| current == *self)
    }
}

/// The trust/ownership scope a producer may be shared within.
///
/// Solo sessions share across the viewers the serving gate authorizes (a
/// per-user grant re-check + an attached reader); guests share only within
/// one share token; a party room's session stays the room's own (presence,
/// not refcount, owns its lifecycle).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ShareScope {
    /// An authenticated user's session (shareable by any attached viewer).
    Solo,
    /// A share-token guest session (shareable only within the token).
    Guest(String),
    /// A party-owned session (shareable only within the room).
    Party(PartyId),
}

/// The rendition ladder reduced to its identity (`name@WxH:bitrate`).
///
/// The ladder is deterministic for a source, but folding it into the key
/// makes the contract explicit: a config/encoder change that alters the
/// ladder must never attach a client to a producer built for another shape.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct LadderKey(Vec<(String, u32, u32, u32)>);

impl LadderKey {
    /// Reduce the active tiers to their comparable identity.
    pub(crate) fn from_tiers(tiers: &[RenditionTier]) -> Self {
        Self(
            tiers
                .iter()
                .map(|t| (t.name.to_string(), t.width, t.height, t.video_bitrate_kbps))
                .collect(),
        )
    }
}

/// The audio handling reduced to its identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum AudioKey {
    /// Re-encode with this ffmpeg encoder.
    Reencode(&'static str),
    /// Bitstream passthrough.
    Passthrough,
}

impl From<HlsAudioMode> for AudioKey {
    fn from(mode: HlsAudioMode) -> Self {
        match mode {
            HlsAudioMode::Reencode(encoder) => AudioKey::Reencode(encoder),
            HlsAudioMode::Passthrough => AudioKey::Passthrough,
        }
    }
}

/// The output video codec reduced to its identity (`OutputCodec` is not
/// `Hash`; the key stays self-contained so a future codec is a compile
/// error here rather than a collision).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CodecKey {
    /// H.264.
    H264,
    /// H.265 / HEVC.
    Hevc,
    /// AV1.
    Av1,
}

impl From<OutputCodec> for CodecKey {
    fn from(codec: OutputCodec) -> Self {
        match codec {
            OutputCodec::H264 => CodecKey::H264,
            OutputCodec::Hevc => CodecKey::Hevc,
            OutputCodec::Av1 => CodecKey::Av1,
        }
    }
}

/// Start positions are compared at millisecond precision: the request is a
/// float, and `f64` has no total order usable as a hash key. Sub-millisecond
/// differences are not a distinct transcode window.
fn quantize_start_seconds(start_seconds: f64) -> i64 {
    if !start_seconds.is_finite() || start_seconds <= 0.0 {
        return 0;
    }
    (start_seconds * 1_000.0).round() as i64
}

/// One shared producer's identity (R3c).
///
/// Two `start` requests with equal keys attach to the same session: same
/// source revision, same anchor, same ladder, same audio/codec shape, and
/// the same sharing scope.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SessionShareKey {
    /// Who the producer may be shared with.
    pub(crate) scope: ShareScope,
    /// The item being transcoded.
    pub(crate) item_id: ItemId,
    /// The source revision (mtime + size).
    pub(crate) source: SourceIdentity,
    /// The playback anchor in milliseconds.
    pub(crate) start_ms: i64,
    /// The rendition ladder shape.
    pub(crate) ladder: LadderKey,
    /// The audio handling.
    pub(crate) audio: AudioKey,
    /// The output video codec.
    pub(crate) output_codec: CodecKey,
}

impl SessionShareKey {
    /// Build the key for a session start.
    pub(crate) fn new(
        scope: ShareScope,
        item_id: ItemId,
        source: SourceIdentity,
        start_seconds: f64,
        tiers: &[RenditionTier],
        audio: HlsAudioMode,
        output_codec: OutputCodec,
    ) -> Self {
        Self {
            scope,
            item_id,
            source,
            start_ms: quantize_start_seconds(start_seconds),
            ladder: LadderKey::from_tiers(tiers),
            audio: AudioKey::from(audio),
            output_codec: CodecKey::from(output_codec),
        }
    }
}

/// One attached reader: who it is (for the serving gate) and when it
/// attached (diagnostics only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReaderLease {
    /// The owning worker account (or the guest-token key for guest readers).
    pub(crate) user_id: String,
    /// When the reader attached.
    pub(crate) attached_at: Instant,
}

/// Hard bound on readers attached to one producer.
const MAX_READERS_PER_SESSION: usize = 32;

/// Per-account reader bound. At either cap the table evicts only the same
/// account's oldest lease; a newcomer cannot evict another viewer's lease.
/// If the global table is full of other accounts, the attach is refused.
const MAX_READERS_PER_USER: usize = 8;

/// Result of an attach attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttachOutcome {
    Attached,
    /// Global capacity is held by other accounts; the caller should retry.
    Refused,
}

/// The readers currently attached to a session (R3a/R3c).
///
/// Readers are keyed by an opaque identity (`user:client`, or a synthetic
/// `user:anon:<uuid>` for clients that send no `client_session_id`), so a
/// single tab can detach without taking down another tab of the same user.
#[derive(Debug, Default)]
pub(crate) struct ReaderTable {
    readers: HashMap<String, ReaderLease>,
    /// When the table last became empty — the last-reader grace clock.
    last_left_at: Option<Instant>,
}

impl ReaderTable {
    /// Attach `key` (idempotent: a re-attach refreshes the lease and cancels
    /// any pending last-reader cancellation).
    ///
    /// At [`MAX_READERS_PER_USER`] only that account's oldest lease is
    /// evicted. At [`MAX_READERS_PER_SESSION`] the same rule applies; if the
    /// table is full of other accounts, the attach is refused instead of
    /// breaking another viewer's lease.
    pub(crate) fn attach(&mut self, key: String, user_id: String, now: Instant) -> AttachOutcome {
        let key = match self.readers.entry(key) {
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                entry.insert(ReaderLease {
                    user_id,
                    attached_at: now,
                });
                self.last_left_at = None;
                return AttachOutcome::Attached;
            }
            std::collections::hash_map::Entry::Vacant(entry) => entry.into_key(),
        };

        let user_count = self
            .readers
            .values()
            .filter(|lease| lease.user_id == user_id)
            .count();
        if user_count >= MAX_READERS_PER_USER {
            // Replace this account's own oldest lease.
            if !self.evict_oldest_for_user(&user_id) {
                return AttachOutcome::Refused;
            }
        } else if self.readers.len() >= MAX_READERS_PER_SESSION
            && !self.evict_oldest_for_user(&user_id)
        {
            // The global table is full and this account owns no lease to
            // replace; never evict another viewer's lease.
            return AttachOutcome::Refused;
        }

        self.readers.insert(
            key,
            ReaderLease {
                user_id,
                attached_at: now,
            },
        );
        // Any attach is a live reader — a pending last-reader grace is void.
        self.last_left_at = None;
        AttachOutcome::Attached
    }

    /// Evict the oldest lease owned by `user_id`. Returns `false` when the
    /// account has no lease to replace.
    fn evict_oldest_for_user(&mut self, user_id: &str) -> bool {
        let oldest = self
            .readers
            .iter()
            .filter(|(_, lease)| lease.user_id == user_id)
            .min_by_key(|(_, lease)| lease.attached_at)
            .map(|(key, _)| key.clone());
        oldest.is_some_and(|key| self.readers.remove(&key).is_some())
    }

    /// Detach exactly `key`. Returns `true` if it was attached. Starts the
    /// last-reader grace clock when the table becomes empty.
    pub(crate) fn detach(&mut self, key: &str, now: Instant) -> bool {
        let removed = self.readers.remove(key).is_some();
        if removed && self.readers.is_empty() {
            self.last_left_at = Some(now);
        }
        removed
    }

    /// Detach every reader owned by `user_id` (the fallback for clients that
    /// send no `client_session_id` on their DELETE). Returns how many were
    /// removed.
    pub(crate) fn detach_user(&mut self, user_id: &str, now: Instant) -> usize {
        let before = self.readers.len();
        self.readers.retain(|_, lease| lease.user_id != user_id);
        let removed = before - self.readers.len();
        if removed > 0 && self.readers.is_empty() {
            self.last_left_at = Some(now);
        }
        removed
    }

    /// Whether any attached reader belongs to `user_id` — the serving gate's
    /// "this user asked to join this producer" check.
    pub(crate) fn has_user(&self, user_id: &str) -> bool {
        self.readers.values().any(|lease| lease.user_id == user_id)
    }

    /// Number of attached readers.
    pub(crate) fn len(&self) -> usize {
        self.readers.len()
    }

    /// When the most recently attached reader attached, or `None` while no
    /// reader is attached. A read-only diagnostics signal (the admin session
    /// inspector's "last activity"); it never participates in lifecycle
    /// decisions, which key off [`Self::last_reader_lapsed`].
    pub(crate) fn last_attached_at(&self) -> Option<Instant> {
        self.readers.values().map(|lease| lease.attached_at).max()
    }

    /// Whether no reader is attached.
    pub(crate) fn is_empty(&self) -> bool {
        self.readers.is_empty()
    }

    /// When the table last became empty (`None` while a reader is attached).
    #[cfg(test)]
    pub(crate) fn last_left_at(&self) -> Option<Instant> {
        self.last_left_at
    }

    /// Start the last-reader grace clock explicitly when the table is already
    /// empty (a caller ending a session it never attached to — a legacy
    /// DELETE without a client id). No-op while a reader is attached.
    pub(crate) fn mark_empty(&mut self, now: Instant) {
        if self.readers.is_empty() && self.last_left_at.is_none() {
            self.last_left_at = Some(now);
        }
    }

    /// Whether the last-reader grace has elapsed with no re-attach — the
    /// session task's cancel trigger.
    pub(crate) fn last_reader_lapsed(&self, now: Instant, grace: Duration) -> bool {
        self.readers.is_empty()
            && self
                .last_left_at
                .is_some_and(|left| now.saturating_duration_since(left) >= grace)
    }
}

/// Opaque reader identity for a `(user, client)` pair. A client that sends no
/// id gets a fresh synthetic one, so it still detaches by user on DELETE but
/// never collides with another tab.
pub(crate) fn reader_key(user_key: &str, client_id: Option<&str>) -> String {
    match client_id {
        Some(client) => format!("{user_key}:{client}"),
        None => format!("{user_key}:anon:{}", uuid::Uuid::new_v4()),
    }
}

/// Current wall-clock instant, split out so tests can pass deterministic
/// values without touching the global clock.
pub(crate) fn now() -> Instant {
    Instant::now()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tier(name: &'static str, w: u32, h: u32, bitrate: u32) -> RenditionTier {
        RenditionTier {
            name,
            width: w,
            height: h,
            video_bitrate_kbps: bitrate,
            bandwidth: 0,
        }
    }

    fn fixed_item() -> ItemId {
        ItemId::parse_str("018f4f3e-6f2a-7c3d-9e4b-1a2b3c4d5e6f").expect("fixed item id")
    }

    fn key(start_seconds: f64) -> SessionShareKey {
        SessionShareKey::new(
            ShareScope::Solo,
            fixed_item(),
            SourceIdentity {
                modified_ms: 1_700_000_000_000,
                size: 42,
            },
            start_seconds,
            &[tier("720p", 1280, 720, 2_800)],
            HlsAudioMode::Reencode("aac"),
            OutputCodec::H264,
        )
    }

    #[test]
    fn share_key_quantizes_start_to_milliseconds() {
        // Same window at sub-millisecond float noise attaches; a genuinely
        // different anchor does not.
        assert_eq!(key(90.0), key(90.000_1));
        assert_ne!(key(90.0), key(90.001));
        // Non-finite/negative anchors collapse to 0 (they are clamped
        // upstream; the key must still be total).
        assert_eq!(key(-5.0), key(0.0));
        assert_eq!(key(f64::NAN), key(0.0));
    }

    #[test]
    fn share_key_changes_with_source_ladder_audio_and_codec() {
        let base = key(10.0);
        let mut changed_source = base.clone();
        changed_source.source.size = 43;
        assert_ne!(base, changed_source, "a resized source is a new producer");

        let mut changed_ladder = base.clone();
        changed_ladder.ladder = LadderKey::from_tiers(&[tier("1080p", 1920, 1080, 5_000)]);
        assert_ne!(base, changed_ladder);

        let mut changed_audio = base.clone();
        changed_audio.audio = AudioKey::Passthrough;
        assert_ne!(base, changed_audio);

        let mut changed_codec = base.clone();
        changed_codec.output_codec = CodecKey::Hevc;
        assert_ne!(base, changed_codec);
    }

    #[test]
    fn share_key_scopes_never_cross() {
        let item = ItemId::new();
        let source = SourceIdentity {
            modified_ms: 1,
            size: 1,
        };
        let tiers = [tier("720p", 1280, 720, 2_800)];
        let make = |scope| {
            SessionShareKey::new(
                scope,
                item.clone(),
                source,
                0.0,
                &tiers,
                HlsAudioMode::Reencode("aac"),
                OutputCodec::H264,
            )
        };
        assert_ne!(make(ShareScope::Solo), make(ShareScope::Guest("t".into())));
        assert_ne!(
            make(ShareScope::Guest("a".into())),
            make(ShareScope::Guest("b".into()))
        );
        assert_ne!(
            make(ShareScope::Party(PartyId::new())),
            make(ShareScope::Solo)
        );
    }

    #[test]
    fn readers_attach_idempotently_and_clear_the_last_left_clock() {
        let start = Instant::now();
        let mut table = ReaderTable::default();
        assert_eq!(
            table.attach("u:tab-1".into(), "u".into(), start),
            AttachOutcome::Attached
        );
        assert_eq!(
            table.attach("u:tab-1".into(), "u".into(), start + Duration::from_secs(1)),
            AttachOutcome::Attached,
            "re-attaching the same client refreshes the lease"
        );
        assert_eq!(table.len(), 1);
        assert!(table.last_left_at().is_none());

        // Second tab: a distinct reader for the same user.
        assert_eq!(
            table.attach("u:tab-2".into(), "u".into(), start),
            AttachOutcome::Attached
        );
        assert_eq!(table.len(), 2);
        assert!(table.has_user("u"));
        assert!(!table.has_user("other"));
    }

    #[test]
    fn last_reader_grace_elapses_only_after_the_whole_table_empties() {
        let start = Instant::now();
        let grace = Duration::from_secs(2);
        let mut table = ReaderTable::default();
        table.attach("a:1".into(), "a".into(), start);
        table.attach("b:1".into(), "b".into(), start);

        assert!(table.detach("a:1", start));
        assert!(
            !table.last_reader_lapsed(start + Duration::from_secs(10), grace),
            "a reader still holds the producer"
        );
        // Detaching an absent reader does not start the clock.
        assert!(!table.detach("a:1", start));
        assert!(table.last_left_at().is_none());

        assert!(table.detach("b:1", start));
        assert_eq!(table.last_left_at(), Some(start));
        assert!(!table.last_reader_lapsed(start + Duration::from_millis(1_999), grace));
        assert!(table.last_reader_lapsed(start + grace, grace));

        // A re-attach inside the grace cancels the pending cancel.
        table.attach("c:1".into(), "c".into(), start + Duration::from_secs(1));
        assert!(!table.last_reader_lapsed(start + Duration::from_secs(30), grace));
    }

    #[test]
    fn detach_user_removes_every_reader_of_that_user_only() {
        let start = Instant::now();
        let mut table = ReaderTable::default();
        table.attach("a:1".into(), "a".into(), start);
        table.attach("a:2".into(), "a".into(), start);
        table.attach("b:1".into(), "b".into(), start);

        assert_eq!(table.detach_user("a", start), 2);
        assert_eq!(table.len(), 1);
        assert!(table.last_left_at().is_none(), "b still reads");

        assert_eq!(table.detach_user("b", start), 1);
        assert!(table.is_empty());
        assert_eq!(table.last_left_at(), Some(start));
    }

    #[test]
    fn per_user_reader_cap_evicts_only_that_users_oldest_lease() {
        // A client that reconnects with a fresh identity every time must not
        // grow its own share without limit, and must never evict a different
        // account's lease.
        let start = Instant::now();
        let mut table = ReaderTable::default();
        for i in 0..(MAX_READERS_PER_USER + 4) {
            assert_eq!(
                table.attach(
                    format!("u:tab-{i}"),
                    "u".into(),
                    start + Duration::from_millis(i as u64),
                ),
                AttachOutcome::Attached
            );
        }
        assert_eq!(table.len(), MAX_READERS_PER_USER);
        assert!(
            !table.detach("u:tab-0", start),
            "the oldest own reader was evicted at the per-user cap"
        );
        assert!(
            table.detach(&format!("u:tab-{}", MAX_READERS_PER_USER + 3), start),
            "the newest reader is retained"
        );

        // A second account is untouched by the first account's churn.
        assert_eq!(
            table.attach("v:tab-1".into(), "v".into(), start),
            AttachOutcome::Attached
        );
        assert!(table.has_user("v"));
    }

    #[test]
    fn global_reader_cap_refuses_a_new_account_instead_of_evicting() {
        let start = Instant::now();
        let mut table = ReaderTable::default();
        for i in 0..MAX_READERS_PER_SESSION {
            assert_eq!(
                table.attach(
                    format!("u{i}:tab-1"),
                    format!("u{i}"),
                    start + Duration::from_millis(i as u64),
                ),
                AttachOutcome::Attached
            );
        }
        assert_eq!(table.len(), MAX_READERS_PER_SESSION);
        assert_eq!(
            table.attach("newcomer:tab-1".into(), "newcomer".into(), start),
            AttachOutcome::Refused,
            "a full table of other accounts must not be raided"
        );
        assert_eq!(table.len(), MAX_READERS_PER_SESSION);
        assert!(table.has_user("u0"));
    }

    #[tokio::test]
    async fn source_identity_fingerprints_mtime_and_size() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("source.mkv");
        tokio::fs::write(&path, b"abcd").await.expect("write");

        let identity = SourceIdentity::read(&path).await.expect("identity");
        assert_eq!(identity.size, 4);
        assert!(identity.still_matches(&path).await);

        // A resize changes the fingerprint.
        tokio::fs::write(&path, b"abcdef").await.expect("rewrite");
        assert!(!identity.still_matches(&path).await);

        // A removed source no longer matches.
        let fresh = SourceIdentity::read(&path).await.expect("fresh identity");
        tokio::fs::remove_file(&path).await.expect("remove");
        assert!(!fresh.still_matches(&path).await);
    }
}
