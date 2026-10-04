//! Pure intro/credits detection algorithm.
//!
//! Consumes plain per-episode audio fingerprints and returns content-time
//! intervals; no I/O, no database. The ffmpeg PCM/black-run extraction lives
//! in the media layer, and core maps intervals to persisted markers.

use mariner_types::ItemId;

/// A content-time interval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// The stable detector contract (D-9): phases 2B, the API, and persistence
/// depend only on this. Everything beneath — frame sizes, FFT, band counts,
/// alignment offsets — is prototype implementation detail of the default
/// [`SimilarityDetector`] and may be replaced without touching 2B.
pub trait IntroCreditsDetector: Send + Sync {
    /// Detect intro/credits runs from per-episode audio hashes. Returns one
    /// entry per input signal; `None` when that episode had no qualifying run
    /// (specials, recap-heavy episodes, extraction misses — D-7 two-tier).
    fn detect(&self, signals: &[EpisodeSignals]) -> DetectionOutcome;
}

/// Per-episode audio hashes handed to the detector.
#[derive(Debug, Clone)]
pub struct EpisodeSignals {
    pub item_id: ItemId,
    /// Probed duration in seconds — anchors the credits window in content time.
    pub duration_seconds: f64,
    /// Per-second hashes of the opening window (content-relative indices).
    pub opening: Vec<u64>,
    /// Per-second hashes of the closing window (window-local indices).
    pub closing: Vec<u64>,
    /// The closing window's actual extracted length — `content = duration −
    /// window_len + local` (window_len bound here, never inferred, D-9/R3).
    pub credits_window_len: u32,
}

/// What the detector found. `confidence` is the mean consensus agreement over
/// the detected runs (0–1) — a diagnostic stored on markers, never a gate
/// (D-6).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetectionOutcome {
    /// Per-episode detected intro (parallel to the input signals).
    pub intros: Vec<Option<Interval>>,
    /// Per-episode detected credits (parallel to the input signals), in
    /// content time.
    pub credits: Vec<Option<Interval>>,
    pub confidence: f64,
    pub diagnostics: DetectionDiagnostics,
}

/// Run bounds + vote counts for the 2A corpus-validation stage — how many
/// episodes agreed at each detected position.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetectionDiagnostics {
    /// `(episode ordinal, start, end)` per episode with an intro run.
    pub intro_runs: Vec<(usize, usize, usize)>,
    /// `(episode ordinal, start, end)` per episode with a credits run.
    pub credits_runs: Vec<(usize, usize, usize)>,
    /// Per-position consensus votes over the detected runs (0..n−1).
    pub votes: Vec<usize>,
    /// Intro variant clusters (episode ordinals, B.11 step 4).
    pub intro_clusters: Vec<Vec<usize>>,
    /// Credits variant clusters (episode ordinals, B.11 step 4).
    pub credits_clusters: Vec<Vec<usize>>,
    /// Intro window's season coverage — the classification prior value
    /// (fraction of episodes in qualifying clusters).
    pub intro_coverage: f64,
    /// Credits window's season coverage.
    pub credits_coverage: f64,
    /// Per-episode intro rejection reason (parallel to the input signals;
    /// `None` = a qualifying run was produced). Diagnostic only — never read
    /// by any gate (same role as `confidence`, D-16/D-17).
    pub intro_rejections: Vec<Option<RejectionReason>>,
    /// Per-episode credits rejection reason (parallel to the input signals).
    pub credits_rejections: Vec<Option<RejectionReason>>,
}

/// Why a window produced no marker for an episode — the corpus-validation
/// vocabulary (B.11 step 1). Diagnostic only, never read by any gate: the
/// `detection_method`/`confidence` fields on markers hold the same role, and
/// this extends it to *absences*. Stored as an explicit enum so the 2A corpus
/// pass can score recall per failure class instead of eyeballing "no marker
/// found" and wondering which gate killed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectionReason {
    /// The season had fewer than `min_episodes` analyzable episodes, so audio
    /// consensus never ran (structural credits still may, D-12).
    BelowSeasonFloor,
    /// The episode's variant group was below the episode floor — including
    /// the singleton case where no pair shared a ≥ `MIN_RUN_LEN` run, so the
    /// group never formed past the episode itself. Two episodes sounding
    /// similar is not consensus (D-6), and neither is a sub-floor shared
    /// fragment (e.g. 12 s at the 15 s floor).
    GroupBelowFloor,
    /// A shared run existed but was shorter than the detector's run-length
    /// floor (`min_run_len` — production `MIN_RUN_LEN`).
    RunTooShort,
    /// The run's hashes were all identical (digital silence) — no evidence
    /// of shared content (D-3).
    TrivialRun,
    /// No long shared segment with any qualifying group.
    NoSharedSegment,
    /// The episode sat in a qualifying group but produced no qualifying run
    /// (truncated extraction / offset-incompatible window).
    NoRunInGroup,
    /// Qualifying runs existed but the season's qualifying coverage fell
    /// below `min_season_coverage` — recurring ≠ intro (the Al Haqaeb
    /// theme-musical shape).
    SeasonCoverage,
    /// Orchestration-level: the item had no probe result.
    NoProbe,
    /// Orchestration-level: the episode is shorter than the 60 s analysis
    /// floor.
    TooShort,
    /// Orchestration-level: a window extraction failed (D-7 two-tier — the
    /// episode degrades to non-voting, it never fails the season).
    ExtractionFailed,
    /// Structural: no black-frame run reached the minimum length inside the
    /// credits window.
    StructuralNoBlackRun,
    /// Structural: a qualifying black run existed but ended too far from the
    /// file end (the end-anchor gate, Al-Zeer E36 shape).
    StructuralEndAnchor,
    /// Structural: the black-frame scan itself failed (ffmpeg error) — the
    /// episode is left without a structural fallback (D-7 two-tier, reused).
    StructuralScanFailed,
}

// ---------------------------------------------------------------------------
// Prototype fingerprint (D-9 — replaceable implementation detail)
// ---------------------------------------------------------------------------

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
// Prototype fingerprint constants — explicitly NOT architecture (D-9).
pub const PCM_SAMPLE_RATE: usize = 8000;
pub const FRAME_SAMPLES: usize = PCM_SAMPLE_RATE; // 1 s
pub const FFT_SIZE: usize = 512;
pub const SUB_WINDOW: usize = 512;
pub const SUB_HOP: usize = 470;
pub const SUB_COUNT: usize = (FRAME_SAMPLES - SUB_WINDOW) / SUB_HOP + 1;
/// Log-spaced band count — public so the prototype hash variants (lab tool,
/// D-9 swappable) build on the same energy grid.
pub const BAND_COUNT: usize = 24;

/// 24 log-spaced band ranges over FFT bins 2..=255 (DC and Nyquist excluded).
pub fn band_ranges() -> &'static [(usize, usize)] {
    use std::sync::OnceLock;
    static RANGES: OnceLock<Vec<(usize, usize)>> = OnceLock::new();
    RANGES.get_or_init(|| {
        let min_bin = 2.0f64.ln();
        let max_bin = 255.0f64.ln();
        (0..BAND_COUNT)
            .map(|b| {
                let lo = (min_bin + (max_bin - min_bin) * (b as f64 / BAND_COUNT as f64))
                    .exp()
                    .round() as usize;
                let hi = (min_bin + (max_bin - min_bin) * ((b + 1) as f64 / BAND_COUNT as f64))
                    .exp()
                    .round() as usize;
                (lo.max(2), hi.max(2).max(lo.max(2)))
            })
            .collect()
    })
}

/// One complex sample for the internal FFT.
#[derive(Debug, Clone, Copy, Default)]
pub struct Complex {
    pub re: f64,
    pub im: f64,
}

/// Iterative radix-2 Cooley–Tukey FFT, in place. `buffer.len` must be a
/// power of two. Internal and dependency-free: the transform is a
/// fixed 512-point frame — a crate would be unjustified weight for that, and
/// the whole fingerprint is prototype/replaceable anyway (D-9).
pub fn fft_radix2(buffer: &mut [Complex]) {
    let n = buffer.len();
    debug_assert!(n.is_power_of_two());
    // Bit-reversal permutation.
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            buffer.swap(i, j);
        }
    }
    // Butterfly stages.
    let mut len = 2usize;
    while len <= n {
        let angle = -2.0 * std::f64::consts::PI / len as f64;
        let (step_re, step_im) = (angle.cos(), angle.sin());
        let half = len / 2;
        for start in (0..n).step_by(len) {
            let (mut w_re, mut w_im) = (1.0f64, 0.0f64);
            for k in 0..half {
                let even = start + k;
                let odd = even + half;
                let (t_re, t_im) = (
                    w_re * buffer[odd].re - w_im * buffer[odd].im,
                    w_re * buffer[odd].im + w_im * buffer[odd].re,
                );
                buffer[odd].re = buffer[even].re - t_re;
                buffer[odd].im = buffer[even].im - t_im;
                buffer[even].re += t_re;
                buffer[even].im += t_im;
                // Advance the twiddle factor by the stage angle.
                let next_re = w_re * step_re - w_im * step_im;
                let next_im = w_re * step_im + w_im * step_re;
                w_re = next_re;
                w_im = next_im;
            }
        }
        len <<= 1;
    }
}

/// Mean log band energy per one-second frame (the hash input, D-9). Exposed
/// so prototype hash variants (the `--lab` tool, future second-order bits)
/// build on the same energy grid instead of re-deriving the FFT.
pub fn frame_log_energies(pcm: &[u8]) -> Vec<Vec<f64>> {
    // Little-endian s16 mono — the runner always decodes 8 kHz s16le, so the
    // byte stream is even-length; `as_chunks` (like `chunks_exact` before it)
    // drops a trailing partial byte that cannot occur in practice.
    let samples: Vec<i16> = pcm
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes(*b))
        .collect();

    let mut frames = Vec::new();
    for frame in samples.chunks(FRAME_SAMPLES) {
        // Skip a trailing partial second (ffmpeg windows can end early) —
        // runs are ≥ 30 s, so a sub-second tail carries no signal.
        if frame.len() < FRAME_SAMPLES {
            break;
        }
        // Mean raw band energy across the sub-windows.
        let mut band_energy = [0f64; BAND_COUNT];
        for w in 0..SUB_COUNT {
            let start = w * SUB_HOP;
            let mut fft = vec![Complex::default(); FFT_SIZE];
            for (k, sample) in frame[start..start + SUB_WINDOW].iter().enumerate() {
                fft[k].re = *sample as f64 / 32768.0;
            }
            fft_radix2(&mut fft);
            for (b, &(lo, hi)) in band_ranges().iter().enumerate() {
                let mut energy = 0.0f64;
                for c in &fft[lo..=hi] {
                    energy += c.re * c.re + c.im * c.im;
                }
                band_energy[b] += energy / (hi - lo + 1) as f64;
            }
        }
        frames.push(
            band_energy
                .iter()
                .map(|e| (e / SUB_COUNT as f64 + 1e-9).ln())
                .collect(),
        );
    }
    frames
}

/// Fingerprint mono s16le 8 kHz PCM into one 45-bit hash per second — the
/// class-1 fix (B.11 step 2, corpus-validated): **spectral-only**, slope-back
/// 23 bits (band b vs b−1, the spectral shape) + curvature 22 bits (the sign
/// of (l[b]−l[b−1]) vs (l[b+1]−l[b]), the shape's second derivative). The
/// earlier 47-bit hash added 24 temporal bits (band b vs the previous
/// second); the 11.21.63 corpus showed those are the FRAGILE half — per-episode
/// mixing changes flip 6.17 temporal bits on average vs 3.11 spectral ones, so
/// shared-but-acoustically-fragile intros (11.21.63: 43–78% agreement at
/// tolerance 8, undetected) collapse to 96% at tolerance 12 once the temporal
/// bits are gone. Spectral-only also holds the solid cases (13RW 100%, the
/// re-encode control 100%) and stays tight on different content (2/53 seconds).
pub fn fingerprint_pcm(pcm: &[u8]) -> Vec<u64> {
    let frames = frame_log_energies(pcm);

    frames
        .iter()
        .map(|l| {
            let mut hash = 0u64;
            // Spectral-shape bits (slope sign) — the most encoding-robust.
            for b in 1..BAND_COUNT {
                if l[b] > l[b - 1] {
                    hash |= 1 << (b - 1);
                }
            }
            // Curvature bits (second derivative of the shape) — invariant to
            // per-band constant offsets, robust to EQ-style mixing shifts.
            for b in 1..BAND_COUNT - 1 {
                let left = l[b] - l[b - 1];
                let right = l[b + 1] - l[b];
                if left > right {
                    hash |= 1 << (BAND_COUNT - 1 + (b - 1));
                }
            }
            hash
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Prototype alignment + consensus (D-6: one gate — no secondary thresholds)
// ---------------------------------------------------------------------------

/// Alignment offset search range, cold-open guard, minimum run length and
/// gap tolerance — prototype constants, tunable in 2A. The guard is small
/// (5 s): a show whose intro starts at 0:00 must still be found, and short
/// channel-idents are already rejected by `MIN_RUN_LEN`. `MIN_RUN_LEN` is 20
/// s and runs may bridge internal holes of up to `GAP_TOLERANCE` s — a real
/// short intro (e.g. 13 Reasons Why: 26 s intro split by a 4 s per-episode
/// difference) must still be found; Al Haqaeb's 7–10 s broadcast ident stays
/// rejected (2A corpus, B.9.5).
///
/// The opening window is aligned over the WHOLE window: a cold open/recap can
/// push the intro anywhere in it (11.22.63: intros at 0 s / 59 s / 139 s), so
/// the pairwise offset is unbounded within the window. The closing window is
/// end-anchored — the outro is expected near the file end, and a wide search
/// could lock onto mid-window shared scenes instead of the credits — so
/// closing alignment stays narrow.
pub const CLOSING_ALIGN_RANGE: i64 = 15;
/// Window-local positions excluded from consensus voting at the start of a
/// scan. **0** since the class-1 fix (B.11 step 2): the 45-bit spectral-only
/// hash has no first-frame weakness — the old 47-bit hash's temporal half was
/// zero at t=0 (no previous second), which the guard skipped. Spectral hashes
/// are full-strength from frame 0, so a start-of-episode intro (13RW, Vikings,
/// 11.21.63 E01 — owner ground truth [0, 55]) must be detectable from 0.
/// Short per-episode lead-ins can't fake a run: positions only start a run
/// when the cluster actually agrees there, and sub-MIN_RUN_LEN fragments are
/// rejected by `accept_run`.
pub const COLD_OPEN_GUARD: usize = 0;
/// The agreeing-run floor for audio consensus (D-3 conservatism vs short
/// recurring non-intro content). Corpus-adopted 20 → 15 on 2026-09-02: the
/// A/B recovered Breaking Bad's 16–17 s title cards (0 → 3/3 verified,
/// totals ±10s 1.00/1.00 precision) with NO false intros on the FP-guard
/// shows (Al Haqaeb 30 eps — the recurring musical still rejected by the
/// coverage prior; Al-Zeer Salem 40 eps — clean). The band below 15 s
/// remains unsupported by design: shorter fragments are closer to stings
/// than title cards, and the monitored class (majority-recurring 15–19 s
/// non-intro) stays tracked by the --eval corpus.
pub const MIN_RUN_LEN: usize = 15;
pub const GAP_TOLERANCE: usize = 5;

/// Popcount of the XOR of two hashes — how many fingerprint bits disagree
/// between two seconds of audio. The matcher counts a pair as "same" when
/// this is ≤ the detector's `match_tolerance` (re-encoding perturbs a few
/// bits; exact equality never survives real copies).
pub fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// All-pairs best alignment offsets (no fixed reference — a double-length or
/// recap-heavy episode never anchors the consensus, D-9/R1). `offsets[i][j]`
/// aligns hashes of `j` onto `i`: `H_j[t + offsets[i][j]] ≈ H_i[t]` (within
/// `match_tolerance` bits). `offset_range` bounds the search — the opening
/// window searches the whole window (intro position varies with the cold
/// open), the closing window stays narrow. Returns the offsets and the
/// **longest agreeing run per pair at the chosen offset** — the input to
/// variant clustering (B.11 step 4).
///
/// Alignment is **per pair** (`min(len_i, len_j)`), never the season-wide
/// minimum window: a single episode with a truncated/partial extraction
/// (corrupt rip — the Vikings S03E06 case) must not collapse every pair's
/// scan range to its short window and blind the whole season's consensus.
///
/// Each offset is scored by its **longest agreeing run**, with total matches
/// as the tiebreak (B.11 class-1 follow-up): the recurring intro is a long
/// contiguous block, while coincidental content similarity is scattered —
/// max-total-matches scoring let unrelated episode content out-vote a
/// 52 s intro on 8-episode seasons (11.21.63: pairs aligned to content,
/// consensus votes collapsed). Longest-run scoring keeps the alignment on
/// the shared segment. A spurious long run is not a risk at this tolerance:
/// random agreement is ~4% per second, so a ≥ 15 s run has probability
/// effectively zero.
pub fn align_hashes(
    hashes: &[Vec<u64>],
    match_tolerance: u32,
    offset_range: i64,
) -> (Vec<Vec<i64>>, Vec<Vec<usize>>) {
    let n = hashes.len();
    let mut offsets = vec![vec![0i64; n]; n];
    let mut best_runs = vec![vec![0usize; n]; n];
    for i in 0..n {
        for j in 0..n {
            if i == j {
                continue;
            }
            let (ha, hb) = (&hashes[i], &hashes[j]);
            let pair_len = ha.len().min(hb.len());
            let mut best = 0i64;
            let mut best_score = 0u64;
            let mut best_run_len = 0usize;
            for d in -offset_range..=offset_range {
                let (mut run, mut best_run, mut total) = (0usize, 0usize, 0usize);
                for (t, h_a) in ha.iter().enumerate().take(pair_len) {
                    let jt = t as i64 + d;
                    if jt < 0 || jt >= hb.len() as i64 {
                        run = 0;
                        continue;
                    }
                    if hamming(*h_a, hb[jt as usize]) <= match_tolerance {
                        run += 1;
                        total += 1;
                        if run > best_run {
                            best_run = run;
                        }
                    } else {
                        run = 0;
                    }
                }
                // Longest run first; total matches break ties.
                let score = ((best_run as u64) << 32) | (total as u64);
                if score > best_score {
                    best_score = score;
                    best = d;
                    best_run_len = best_run;
                }
            }
            offsets[i][j] = best;
            best_runs[i][j] = best_run_len;
        }
    }
    (offsets, best_runs)
}

/// A run whose hashes are all identical (digital silence fingerprints to a
/// constant hash) carries no evidence of *shared content* — reject it rather
/// than letting a silent stretch masquerade as an intro (D-3 conservatism).
pub fn trivial_run(hashes: &[u64], start: usize, end: usize) -> bool {
    let first = hashes[start];
    hashes[start..end].iter().all(|&h| h == first)
}

/// Accept a candidate run `[start, end)` in episode `i` (span may include
/// internal consensus holes ≤ `GAP_TOLERANCE`), or drop the votes it
/// collected when it fails the length / triviality gate. `qual_count` is the
/// number of *qualifying* positions in the run — what the votes list holds
/// (the span can exceed it when holes were bridged). `outcome` is the
/// episode's per-window rejection slot: `None` on accept, or the reason on
/// reject (only when no stronger outcome is already recorded). `min_run_len`
/// is the detector's floor (the corpus A/B knob; production default
/// `MIN_RUN_LEN`).
#[allow(clippy::too_many_arguments)] // internal helper; the args are the run's full context
pub fn accept_run(
    runs: &mut Vec<(usize, usize, usize)>,
    votes: &mut Vec<(usize, usize)>,
    hashes: &[Vec<u64>],
    i: usize,
    start: usize,
    end: usize,
    qual_count: usize,
    outcome: &mut Option<RejectionReason>,
    min_run_len: usize,
) {
    let span = end - start;
    if span >= min_run_len && !trivial_run(&hashes[i], start, end) {
        runs.push((i, start, end));
        *outcome = None;
    } else {
        votes.truncate(votes.len().saturating_sub(qual_count));
        if *outcome == Some(RejectionReason::NoSharedSegment) {
            *outcome = Some(if span < min_run_len {
                RejectionReason::RunTooShort
            } else {
                RejectionReason::TrivialRun
            });
        }
    }
}

/// Disjoint episode groups where every pair shares a long agreeing run —
/// variant clustering (B.11 step 4). Episodes in the same group share one
/// recurring segment (intro variant A); different groups share nothing long
/// enough to count. Union-find over the pairwise longest-run matrix.
pub fn union_find_groups(n: usize, edge: impl Fn(usize, usize) -> bool) -> Vec<Vec<usize>> {
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        let mut root = x;
        while parent[root] != root {
            root = parent[root];
        }
        while parent[x] != root {
            let next = parent[x];
            parent[x] = root;
            x = next;
        }
        root
    }
    let mut parent: Vec<usize> = (0..n).collect();
    for i in 0..n {
        for j in (i + 1)..n {
            if edge(i, j) {
                let (ri, rj) = (find(&mut parent, i), find(&mut parent, j));
                if ri != rj {
                    parent[ri] = rj;
                }
            }
        }
    }
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> =
        std::collections::BTreeMap::new();
    for i in 0..n {
        groups.entry(find(&mut parent, i)).or_default().push(i);
    }
    groups.into_values().collect()
}

/// The result of one window's consensus pass.
pub struct RunDetection {
    /// Per-episode `(ordinal, start, end)` runs (window-local seconds;
    /// `end` is the last qualifying position + 1).
    pub runs: Vec<(usize, usize, usize)>,
    /// `(vote count, cluster size)` per qualifying position inside accepted
    /// runs — the cluster size lets confidence normalize by `(cluster − 1)`
    /// instead of the whole season (a 3-episode variant group's votes are
    /// out of 2, not out of n−1, B.11 step 4).
    pub votes: Vec<(usize, usize)>,
    /// Mean per-position agreement within each run's cluster.
    pub confidence: f64,
    /// The variant groups this detection was computed over — episode
    /// ordinals clustered by mutual long-run agreement (B.11 step 4).
    /// Diagnostic surface for the lab binary; not read by any gate.
    pub clusters: Vec<Vec<usize>>,
    /// Fraction of the season covered by qualifying (≥ `min_episodes`)
    /// clusters — the classification-stage prior. Runs are dropped when
    /// this falls below the caller's `min_season_coverage`: recurring ≠
    /// intro (a musical sting in 6/30 episodes is real repetition but not
    /// an intro).
    pub coverage: f64,
    /// Per-episode outcome (parallel to the input hashes): `None` = a run
    /// was accepted; `Some(reason)` = why this window produced nothing for
    /// the episode. Corpus diagnostics (B.11 step 1) — never a gate.
    pub outcomes: Vec<Option<RejectionReason>>,
}

/// Consensus gate, scoped to variant clusters (B.11 step 4): episodes first
/// split into groups by mutual long-run agreement (`union_find_groups`), then
/// each group ≥ `min_episodes` runs the season-wide gate on its OWN members —
/// a position in episode `i` counts when at least `ceil(ratio × (c−1))` of
/// the OTHER cluster members match there (floor 2; D-6, scaled per cluster).
/// Runs may bridge internal holes of up to `GAP_TOLERANCE` consecutive
/// non-qualifying positions. `align_range` bounds the pairwise offset search
/// (whole window for intros, narrow for credits).
///
/// The season-wide gate washes out minority variants (3-of-7 episodes sharing
/// intro B get only 2 votes against a season-wide threshold); per-cluster
/// gating detects every group of ≥ `min_episodes` episodes that genuinely
/// shares a segment. Episodes in no qualifying group get no marker.
pub fn find_repeating_run(
    hashes: &[Vec<u64>],
    consensus_ratio: f64,
    match_tolerance: u32,
    align_range: i64,
    min_episodes: usize,
    min_season_coverage: f64,
    min_run_len: usize,
) -> RunDetection {
    let n = hashes.len();
    let mut out = RunDetection {
        runs: Vec::new(),
        votes: Vec::new(),
        confidence: 0.0,
        clusters: Vec::new(),
        coverage: 0.0,
        outcomes: vec![Some(RejectionReason::NoSharedSegment); n],
    };
    if n < 2 {
        return out;
    }
    let (offsets, best_runs) = align_hashes(hashes, match_tolerance, align_range);

    // Variant clustering: pairs sharing a ≥ min_run_len agreeing run belong
    // to one group; pairs whose content is unrelated never form an edge.
    let groups = union_find_groups(n, |i, j| best_runs[i][j] >= min_run_len);
    out.clusters = groups.clone();

    for members in groups {
        let c = members.len();
        if c < min_episodes {
            // A real pair/group below the consensus floor (D-6) — but NOT a
            // singleton: an episode with no ≥ min_run_len edge to anyone
            // shares nothing at all (NoSharedSegment), which is a different
            // corpus diagnosis than "agrees with someone, but not enough".
            if c >= 2 {
                for &i in &members {
                    if out.outcomes[i] == Some(RejectionReason::NoSharedSegment) {
                        out.outcomes[i] = Some(RejectionReason::GroupBelowFloor);
                    }
                }
            }
            continue; // a 2-episode shared segment is not consensus (D-6 floor)
        }
        let required = ((consensus_ratio * (c as f64 - 1.0)).ceil().max(2.0)) as usize;
        for &i in &members {
            let mut run_start: Option<usize> = None;
            let mut last_qual: Option<usize> = None;
            let mut gap: usize = 0;
            let mut qual_count: usize = 0;
            // Scan the episode's OWN window. The per-member `jt` bounds in the
            // vote below exclude members without a counterpart at t — a
            // truncated window degrades to non-voting (the Vikings S03E06
            // corrupt-rip fix) without collapsing the others' scan range to
            // its short length. Consensus needs only `required` votes, so a
            // position where one member's data starts later still counts when
            // the rest reach the bar.
            for t in COLD_OPEN_GUARD..hashes[i].len() {
                let v = members
                    .iter()
                    .filter(|&&j| {
                        if j == i {
                            return false;
                        }
                        let jt = t as i64 + offsets[i][j];
                        jt >= 0
                            && (jt as usize) < hashes[j].len()
                            && hamming(hashes[i][t], hashes[j][jt as usize]) <= match_tolerance
                    })
                    .count();
                if v >= required {
                    if run_start.is_none() {
                        run_start = Some(t);
                    }
                    last_qual = Some(t);
                    gap = 0;
                    qual_count += 1;
                    out.votes.push((v, c));
                } else if last_qual.is_some() {
                    gap += 1;
                    if gap > GAP_TOLERANCE {
                        // Bridge exhausted — close the run at the last qualifying
                        // position; trailing non-shared content is excluded.
                        // `run_start`/`last_qual` are set together, but take the
                        // pair as one option so an invariant break degrades to
                        // skipping this close instead of panicking the season.
                        if let (Some(start), Some(end)) = (run_start.take(), last_qual.take()) {
                            accept_run(
                                &mut out.runs,
                                &mut out.votes,
                                hashes,
                                i,
                                start,
                                end + 1,
                                qual_count,
                                &mut out.outcomes[i],
                                min_run_len,
                            );
                            qual_count = 0;
                        }
                    }
                }
            }
            // A trailing open run past the last qualifying position.
            if let (Some(start), Some(end)) = (run_start, last_qual) {
                accept_run(
                    &mut out.runs,
                    &mut out.votes,
                    hashes,
                    i,
                    start,
                    end + 1,
                    qual_count,
                    &mut out.outcomes[i],
                    min_run_len,
                );
            } else if out.outcomes[i] == Some(RejectionReason::NoSharedSegment) {
                // In a qualifying group but never reached the vote bar
                // (truncated window / offset-incompatible content).
                out.outcomes[i] = Some(RejectionReason::NoRunInGroup);
            }
        }
    }
    // Classification-stage prior (B.11 step 4 follow-up): intros/credits are
    // treated as a season-level property — (nearly) every episode has one,
    // possibly in variants. This is a PRECISION-FIRST PRODUCT INVARIANT
    // (P7.7), not a universal TV property: pilots, finales, specials and
    // clip shows legitimately lack them, and a season whose recurring
    // segment covers less than `min_season_coverage` gets nothing BY DESIGN
    // — "never show a wrong skip" beats "show a skip for a variant-heavy
    // season". A recurring segment in a minority of episodes (a musical
    // sting, a shared flashback) is real repetition but not an intro. The
    // union of qualifying clusters must cover ≥ min_season_coverage of the
    // season; groups are disjoint, so the union is the sum of their sizes.
    out.coverage = out
        .clusters
        .iter()
        .filter(|g| g.len() >= min_episodes)
        .map(|g| g.len())
        .sum::<usize>() as f64
        / n as f64;
    if out.coverage < min_season_coverage {
        out.runs.clear();
        out.votes.clear();
        out.confidence = 0.0;
        // Episodes that DID produce a run had it taken away by the
        // classification prior — record that, distinct from never having one.
        for outcome in &mut out.outcomes {
            if outcome.is_none() {
                *outcome = Some(RejectionReason::SeasonCoverage);
            }
        }
    } else if !out.votes.is_empty() {
        out.confidence = out
            .votes
            .iter()
            .map(|&(v, c)| v as f64 / (c as f64 - 1.0))
            .sum::<f64>()
            / out.votes.len() as f64;
    }
    out
}

/// The default detector (prototype — replaceable via the trait, D-9).
#[derive(Debug, Clone)]
pub struct SimilarityDetector {
    pub consensus_ratio: f64,
    pub min_episodes: usize,
    /// Hamming bound for "the same second of audio" (re-encoded copies
    /// differ by a handful of fingerprint bits, never zero).
    pub match_tolerance: u32,
    /// A window's clusters must together cover ≥ this fraction of the
    /// season to earn the intro/credits label (classification prior).
    pub min_season_coverage: f64,
    /// Minimum agreeing-run length for consensus (D-3 conservatism vs short
    /// recurring non-intro content). The corpus A/B knob: production builds
    /// via `new` and keeps `MIN_RUN_LEN` (15 since 2026-09-02 — BB's
    /// 16–17 s title cards recovered, FP-guard shows clean); the eval
    /// harness overrides with `with_min_run_len` to A/B against other
    /// floors.
    pub min_run_len: usize,
}

impl SimilarityDetector {
    pub fn new(
        consensus_ratio: f64,
        min_episodes: usize,
        match_tolerance: u32,
        min_season_coverage: f64,
    ) -> Self {
        SimilarityDetector {
            consensus_ratio,
            min_episodes,
            match_tolerance,
            min_season_coverage,
            min_run_len: MIN_RUN_LEN,
        }
    }

    /// Override the agreeing-run floor — the corpus A/B surface (the eval
    /// harness tests 15 against the current 20 without touching the
    /// production default, which stays `MIN_RUN_LEN` until the corpus says
    /// otherwise).
    pub fn with_min_run_len(mut self, min_run_len: usize) -> Self {
        self.min_run_len = min_run_len;
        self
    }
}

impl IntroCreditsDetector for SimilarityDetector {
    fn detect(&self, signals: &[EpisodeSignals]) -> DetectionOutcome {
        let n = signals.len();
        if n < self.min_episodes {
            return DetectionOutcome::default();
        }
        let openings: Vec<Vec<u64>> = signals.iter().map(|s| s.opening.clone()).collect();
        let closings: Vec<Vec<u64>> = signals.iter().map(|s| s.closing.clone()).collect();
        // Intro positions vary with the cold open — search the whole opening
        // window; the outro is end-anchored, so closing stays narrow.
        let intro_range = openings
            .iter()
            .map(|h| h.len())
            .min()
            .unwrap_or(0)
            .saturating_sub(1) as i64;
        let intro = find_repeating_run(
            &openings,
            self.consensus_ratio,
            self.match_tolerance,
            intro_range,
            self.min_episodes,
            self.min_season_coverage,
            self.min_run_len,
        );
        let credits = find_repeating_run(
            &closings,
            self.consensus_ratio,
            self.match_tolerance,
            CLOSING_ALIGN_RANGE,
            self.min_episodes,
            self.min_season_coverage,
            self.min_run_len,
        );

        let mut intros: Vec<Option<Interval>> = vec![None; n];
        for &(i, start, end) in &intro.runs {
            intros[i] = Some(Interval {
                start_seconds: start as f64,
                end_seconds: end as f64,
            });
        }

        // Credits runs are window-local; map to content time per episode
        // (`window_len` from the signal — the bound that keeps short
        // episodes from producing negative timestamps, R3).
        let mut credits_out: Vec<Option<Interval>> = vec![None; n];
        for &(i, start, end) in &credits.runs {
            let window_len = signals[i].credits_window_len as f64;
            let offset = signals[i].duration_seconds - window_len;
            credits_out[i] = Some(Interval {
                start_seconds: offset + start as f64,
                end_seconds: offset + end as f64,
            });
        }

        // Confidence is per-cluster agreement: votes normalize by
        // (cluster_size − 1), so a minority variant group's strong agreement
        // is not diluted by the episodes that don't share it (B.11 step 4).
        let all_votes = intro
            .votes
            .iter()
            .chain(credits.votes.iter())
            .copied()
            .collect::<Vec<_>>();
        let confidence = if all_votes.is_empty() {
            0.0
        } else {
            let sum: f64 = all_votes
                .iter()
                .map(|&(v, c)| v as f64 / (c as f64 - 1.0))
                .sum();
            sum / all_votes.len() as f64
        };

        DetectionOutcome {
            intros,
            credits: credits_out,
            confidence,
            diagnostics: DetectionDiagnostics {
                intro_runs: intro.runs,
                credits_runs: credits.runs,
                votes: all_votes.iter().map(|&(v, _)| v).collect(),
                intro_clusters: intro.clusters,
                credits_clusters: credits.clusters,
                intro_coverage: intro.coverage,
                credits_coverage: credits.coverage,
                intro_rejections: intro.outcomes,
                credits_rejections: credits.outcomes,
            },
        }
    }
}

/// A stable, dependency-free 64-bit hash (FNV-1a) for strings — used for
/// the marker-analysis episode-set fingerprint (D-7): deterministic across
/// processes and versions, unlike `DefaultHasher` (which salts per-process).
pub fn stable_hash(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    format!("{hash:016x}")
}
