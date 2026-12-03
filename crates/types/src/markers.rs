//! Pure marker data and refinement helpers shared by the detector and the media
//! extractor.

/// A sustained black-frame run detected inside a scanned window; window-local
/// seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlackRun {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// How far back the start-refinement probe looks, in seconds: the credits' early
/// text-dense part is often only a few seconds of black frames, which the
/// contiguous phase-1 requirement misses.
pub const START_REFINE_BACK: f64 = 45.0;
/// Merge tolerance for chaining probe segments backward; segments within this gap
/// belong to one sequence.
pub const START_REFINE_GAP: f64 = 2.0;

/// Chain backward through probe segments whose end is within `gap` of the current
/// start, never extending more than `cap` seconds before the original start — a
/// long black fade before the credits is bounded.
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
