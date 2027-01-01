//! HLS session lifecycle decisions, kept pure and testable; [`super`] owns the
//! async orchestration. [`SessionShareKey`] is the identity a producer is shared
//! under, [`ReaderTable`] tracks attendance and the last-reader grace clock, and
//! [`SourceIdentity`] fails a session whose source changed.

use crate::{ItemId, PartyId, SubtitleId};
use mariner_media::color::ColorPlan;
use mariner_media::hardware::OutputCodec;
use mariner_media::hls::{HlsAudioMode, RenditionTier};
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// The identity of the source file a session was minted against: mtime + size,
/// the same anchor the remux cache uses, so a replaced file is a new source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SourceIdentity {
    /// Milliseconds since the Unix epoch.
    pub(crate) modified_ms: i64,
    /// Source length in bytes.
    pub(crate) size: u64,
}

impl SourceIdentity {
    /// A missing/unreadable mtime maps to `0`; size still catches most rewrites.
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

    /// `None` when the source is gone — a session must never start against a
    /// missing file.
    pub(crate) async fn read(path: &Path) -> Option<Self> {
        tokio::fs::metadata(path)
            .await
            .ok()
            .map(|meta| Self::from_metadata(&meta))
    }

    /// A file removed while playing does not match.
    pub(crate) async fn still_matches(&self, path: &Path) -> bool {
        Self::read(path)
            .await
            .is_some_and(|current| current == *self)
    }
}

/// The trust scope a producer may be shared within: solo sessions across the
/// viewers the serving gate authorizes, guests only within one share token, and
/// a party room's session only within the room (presence, not refcount, owns it).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum ShareScope {
    Solo,
    Guest(String),
    Party(PartyId),
}

/// The rendition ladder reduced to its identity (`name@WxH:bitrate`): a config
/// or encoder change that alters the ladder must never attach a client to a
/// producer built for another shape.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct LadderKey(Vec<(String, u32, u32, u32)>);

impl LadderKey {
    pub(crate) fn from_tiers(tiers: &[RenditionTier]) -> Self {
        Self(
            tiers
                .iter()
                .map(|t| (t.name.to_string(), t.width, t.height, t.video_bitrate_kbps))
                .collect(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum AudioKey {
    Reencode(&'static str),
    Passthrough,
    NoAudio,
}

impl From<HlsAudioMode> for AudioKey {
    fn from(mode: HlsAudioMode) -> Self {
        match mode {
            HlsAudioMode::Reencode(encoder) => AudioKey::Reencode(encoder),
            HlsAudioMode::Passthrough => AudioKey::Passthrough,
            HlsAudioMode::NoAudio => AudioKey::NoAudio,
        }
    }
}

/// `OutputCodec` is not `Hash`, so the key enumerates codecs — a new one is a
/// compile error here rather than a collision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CodecKey {
    H264,
    Hevc,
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

/// Start positions are quantized to milliseconds: `f64` has no total order usable
/// as a hash key, and sub-millisecond differences are not a distinct window.
fn quantize_start_seconds(start_seconds: f64) -> i64 {
    if !start_seconds.is_finite() || start_seconds <= 0.0 {
        return 0;
    }
    (start_seconds * 1_000.0).round() as i64
}

/// Color/HDR shape of a producer so SDR and HDR/tone-mapped sessions with the
/// same codec never attach to each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ColorKey {
    LegacySdr,
    ToneMapPq,
    ToneMapHlg,
    TenBitHdrPq,
    TenBitHdrHlg,
    TenBitSdr,
}

impl From<&ColorPlan> for ColorKey {
    fn from(plan: &ColorPlan) -> Self {
        match plan {
            ColorPlan::LegacySdr => ColorKey::LegacySdr,
            ColorPlan::ToneMapToSdr { transfer, .. } => match transfer {
                mariner_media::color::HdrTransfer::Pq => ColorKey::ToneMapPq,
                mariner_media::color::HdrTransfer::Hlg => ColorKey::ToneMapHlg,
            },
            ColorPlan::TenBit { hdr, transfer, .. } => match (hdr, transfer) {
                (true, Some(mariner_media::color::HdrTransfer::Hlg)) => ColorKey::TenBitHdrHlg,
                (true, _) => ColorKey::TenBitHdrPq,
                (false, _) => ColorKey::TenBitSdr,
            },
        }
    }
}

/// Two `start` requests with equal keys attach to the same producer: same source
/// revision, anchor, ladder, audio/codec/color shape, and sharing scope.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct SessionShareKey {
    pub(crate) scope: ShareScope,
    pub(crate) item_id: ItemId,
    pub(crate) source: SourceIdentity,
    pub(crate) start_ms: i64,
    pub(crate) ladder: LadderKey,
    pub(crate) audio: AudioKey,
    pub(crate) audio_index: Option<i64>,
    pub(crate) output_codec: CodecKey,
    pub(crate) color: ColorKey,
    /// The embedded bitmap subtitle track burned into the video, if any. A
    /// burned session must never attach to an unburned producer (or another
    /// track's producer).
    pub(crate) subtitle_track: Option<SubtitleId>,
}

impl SessionShareKey {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        scope: ShareScope,
        item_id: ItemId,
        source: SourceIdentity,
        start_seconds: f64,
        tiers: &[RenditionTier],
        audio: HlsAudioMode,
        output_codec: OutputCodec,
        color: &ColorPlan,
        subtitle_track: Option<SubtitleId>,
    ) -> Self {
        Self {
            scope,
            item_id,
            source,
            start_ms: quantize_start_seconds(start_seconds),
            ladder: LadderKey::from_tiers(tiers),
            audio: AudioKey::from(audio),
            audio_index: None,
            output_codec: CodecKey::from(output_codec),
            color: ColorKey::from(color),
            subtitle_track,
        }
    }
}

/// An attached reader: who it is (for the serving gate) and when it attached
/// (diagnostics only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ReaderLease {
    /// The owning worker account (or the guest-token key for guest readers).
    pub(crate) user_id: String,
    pub(crate) attached_at: Instant,
}

/// Hard bound on readers attached to one producer.
const MAX_READERS_PER_SESSION: usize = 32;

/// Per-account reader bound. At either cap the table evicts only the same
/// account's oldest lease; a newcomer cannot evict another viewer's lease.
/// If the global table is full of other accounts, the attach is refused.
const MAX_READERS_PER_USER: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AttachOutcome {
    Attached,
    /// Global capacity is held by other accounts; the caller should retry.
    Refused,
}

/// Readers attached to one session, keyed by an opaque identity (`user:client`,
/// or a synthetic one for clients with no `client_session_id`), so a single tab
/// can detach without taking down another tab of the same user.
#[derive(Debug, Default)]
pub(crate) struct ReaderTable {
    readers: HashMap<String, ReaderLease>,
    /// When the table last became empty — the last-reader grace clock.
    last_left_at: Option<Instant>,
}

impl ReaderTable {
    /// Attach `key`; a re-attach refreshes the lease and cancels any pending
    /// last-reader cancellation. At either cap only the same account's oldest
    /// lease is evicted, and a full table of other accounts refuses the attach.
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
            // Full of other accounts and this one owns no lease — never evict.
            return AttachOutcome::Refused;
        }

        self.readers.insert(
            key,
            ReaderLease {
                user_id,
                attached_at: now,
            },
        );
        // A live reader voids any pending last-reader grace.
        self.last_left_at = None;
        AttachOutcome::Attached
    }

    /// `false` when the account has no lease to replace.
    fn evict_oldest_for_user(&mut self, user_id: &str) -> bool {
        let oldest = self
            .readers
            .iter()
            .filter(|(_, lease)| lease.user_id == user_id)
            .min_by_key(|(_, lease)| lease.attached_at)
            .map(|(key, _)| key.clone());
        oldest.is_some_and(|key| self.readers.remove(&key).is_some())
    }

    /// `true` if `key` was attached. The last-reader grace clock starts when the
    /// table becomes empty.
    pub(crate) fn detach(&mut self, key: &str, now: Instant) -> bool {
        let removed = self.readers.remove(key).is_some();
        if removed && self.readers.is_empty() {
            self.last_left_at = Some(now);
        }
        removed
    }

    /// Detach every reader of `user_id` — the fallback for clients that send no
    /// `client_session_id` on their DELETE.
    pub(crate) fn detach_user(&mut self, user_id: &str, now: Instant) -> usize {
        let before = self.readers.len();
        self.readers.retain(|_, lease| lease.user_id != user_id);
        let removed = before - self.readers.len();
        if removed > 0 && self.readers.is_empty() {
            self.last_left_at = Some(now);
        }
        removed
    }

    /// The serving gate's "this user asked to join this producer" check.
    pub(crate) fn has_user(&self, user_id: &str) -> bool {
        self.readers.values().any(|lease| lease.user_id == user_id)
    }

    pub(crate) fn len(&self) -> usize {
        self.readers.len()
    }

    /// Diagnostics only (the admin inspector's "last activity"); lifecycle
    /// decisions key off [`Self::last_reader_lapsed`] instead.
    pub(crate) fn last_attached_at(&self) -> Option<Instant> {
        self.readers.values().map(|lease| lease.attached_at).max()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.readers.is_empty()
    }

    /// `None` while a reader is attached.
    #[cfg(test)]
    pub(crate) fn last_left_at(&self) -> Option<Instant> {
        self.last_left_at
    }

    /// Start the grace clock when the table is already empty (a caller ending a
    /// session it never attached to). No-op while a reader is attached.
    pub(crate) fn mark_empty(&mut self, now: Instant) {
        if self.readers.is_empty() && self.last_left_at.is_none() {
            self.last_left_at = Some(now);
        }
    }

    /// The session task's cancel trigger: grace elapsed with no re-attach.
    pub(crate) fn last_reader_lapsed(&self, now: Instant, grace: Duration) -> bool {
        self.readers.is_empty()
            && self
                .last_left_at
                .is_some_and(|left| now.saturating_duration_since(left) >= grace)
    }
}

/// A client with no id gets a fresh synthetic one, so it still detaches by user
/// on DELETE but never collides with another tab.
pub(crate) fn reader_key(user_key: &str, client_id: Option<&str>) -> String {
    match client_id {
        Some(client) => format!("{user_key}:{client}"),
        None => format!("{user_key}:anon:{}", uuid::Uuid::new_v4()),
    }
}

/// Split out so tests can pass deterministic values.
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
            &mariner_media::color::ColorPlan::LegacySdr,
            None,
        )
    }

    #[test]
    fn share_key_quantizes_start_to_milliseconds() {
        // Sub-millisecond float noise attaches; a different anchor does not.
        assert_eq!(key(90.0), key(90.000_1));
        assert_ne!(key(90.0), key(90.001));
        // Non-finite/negative anchors collapse to 0 upstream; the key stays total.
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
        let mut alternate = base.clone();
        alternate.audio_index = Some(2);
        assert_ne!(base, alternate);

        let mut changed_codec = base.clone();
        changed_codec.output_codec = CodecKey::Hevc;
        assert_ne!(base, changed_codec);

        let mut changed_audio_shape = base.clone();
        changed_audio_shape.audio = AudioKey::NoAudio;
        assert_ne!(base, changed_audio_shape);
    }

    #[test]
    fn share_key_isolates_burned_subtitle_tracks() {
        let plain = key(10.0);
        let mut burned_a = plain.clone();
        burned_a.subtitle_track = Some(SubtitleId::new());
        let mut burned_b = plain.clone();
        burned_b.subtitle_track = Some(SubtitleId::new());
        assert_ne!(plain, burned_a, "burned and unburned never share");
        assert_ne!(burned_a, burned_b, "different burned tracks never share");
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
                &mariner_media::color::ColorPlan::LegacySdr,
                None,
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
        // A client reconnecting with a fresh identity must not grow its share
        // without limit, nor evict another account's lease.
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
