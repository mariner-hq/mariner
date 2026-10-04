//! Pure marker data + refinement helpers shared by the detector and the
//! media extractor.

/// A sustained black-frame run detected inside a scanned window (addendum
/// D-13/D-16) — window-local seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlackRun {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// How far back the start-refinement probe looks (seconds) — the credits'
/// early text-dense portion is usually only a few seconds to a minute of
/// black frames that the 25 s contiguous phase-1 requirement misses.
pub const START_REFINE_BACK: f64 = 45.0;
/// Merge tolerance for chaining probe segments backward (seconds) — black
/// segments within this gap belong to the same sequence.
pub const START_REFINE_GAP: f64 = 2.0;

/// Refine a black-run start by chaining backward through probe segments
/// (window-local, from a full-decode 1 fps probe): a segment whose end is
/// within `gap` of the current chain start extends the chain to its own
/// start. The chain never extends more than `cap` seconds before the
/// original run start (a long black fade before the credits is bounded).
/// Returns the refined start.
pub fn refine_run_start(segments: &[(f64, f64)], run_start: f64, cap: f64, gap: f64) -> f64 {
    let mut lo = run_start;
    loop {
        let mut changed = false;
        for &(s, e) in segments {
            if s < lo && e + gap >= lo {
                lo = s;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    lo.max(run_start - cap)
}
