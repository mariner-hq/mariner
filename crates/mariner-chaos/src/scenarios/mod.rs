//! Deterministic fault-injection scenarios.
//!
//! A scenario is self-contained: it creates its tempdir, fake ffmpeg and service,
//! asserts the lifecycle contract, and returns `Err` on a violation. The matrix
//! and its gaps live in `docs/chaos.md`.

use std::future::Future;
use std::pin::Pin;

use mariner_core::TranscodeProfile;

use crate::ChaosResult;

pub mod db_write_burst;
pub mod direct_reader;
pub mod disconnect_burst;
pub mod fake_ffmpeg_sigkill;
pub mod shutdown_sigterm;
pub mod source_unlink;
pub mod stalled_reader;

/// A boxed scenario future (the registry stays object-safe and simple).
pub type ScenarioFuture = Pin<Box<dyn Future<Output = ChaosResult<()>> + Send>>;

pub struct Scenario {
    /// Stable CLI/test name.
    pub name: &'static str,
    /// One-line description shown by `--list`.
    pub description: &'static str,
    pub run: fn() -> ScenarioFuture,
}

/// Every scenario, in documented order.
pub fn all() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "shutdown_sigterm_reaps_child",
            description: "SIGTERM during shutdown reaps the fake ffmpeg inside the grace",
            run: || Box::pin(shutdown_sigterm::run()),
        },
        Scenario {
            name: "fake_ffmpeg_sigkill_tombstone",
            description: "fake ffmpeg SIGKILLs itself; the remux is tombstoned with no orphan",
            run: || Box::pin(fake_ffmpeg_sigkill::run()),
        },
        Scenario {
            name: "source_unlink_mid_session",
            description: "source disappears mid-remux; the job fails cleanly",
            run: || Box::pin(source_unlink::run()),
        },
        Scenario {
            name: "stalled_reader_isolated",
            description: "a non-draining reader is dropped without stalling another reader",
            run: || Box::pin(stalled_reader::run()),
        },
        Scenario {
            name: "db_write_burst_backpressure",
            description: "a burst beyond the writer's capacity blocks instead of growing memory",
            run: || Box::pin(db_write_burst::run()),
        },
        Scenario {
            name: "direct_reader_lifecycle",
            description: "direct transcode capacity returns after stalls, disconnects and shutdown; slow reads finish",
            run: || Box::pin(direct_reader::run()),
        },
        Scenario {
            name: "twenty_disconnects_no_leak",
            description: "20 simultaneous stream disconnects kill every producer with no fd/task leak",
            run: || Box::pin(disconnect_burst::run()),
        },
    ]
}

/// The MP4/H.264/AAC profile every fake transcode targets.
pub(crate) fn mp4_profile() -> TranscodeProfile {
    TranscodeProfile {
        audio_index: None,
        container: "mp4".to_owned(),
        video_codec: Some("h264".to_owned()),
        audio_codec: Some("aac".to_owned()),
    }
}
