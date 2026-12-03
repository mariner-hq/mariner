//! Pure intro/credits detection algorithm: consumes per-episode audio
//! fingerprints and returns content-time intervals, with no I/O or database.
//! The media layer extracts the PCM and core persists the intervals.

#![cfg_attr(test, allow(clippy::panic))]
use mariner_types::ItemId;
pub use mariner_types::{BlackRun, START_REFINE_BACK, START_REFINE_GAP, refine_run_start};

/// A content-time interval, in seconds from the file start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Interval {
    pub start_seconds: f64,
    pub end_seconds: f64,
}

/// The stable detector contract: callers depend only on this. Frame sizes, FFT,
/// band counts and alignment offsets are implementation detail of the default
/// [`SimilarityDetector`] and may be replaced freely.
pub trait IntroCreditsDetector: Send + Sync {
    /// Returns one entry per input signal; `None` when that episode had no
    /// qualifying run (specials, recap-heavy episodes, extraction misses).
    fn detect(&self, signals: &[EpisodeSignals]) -> DetectionOutcome;
}

#[derive(Debug, Clone)]
pub struct EpisodeSignals {
    pub item_id: ItemId,
    /// Probed duration in seconds — anchors the credits window in content time.
    pub duration_seconds: f64,
    /// Per-second hashes of the opening window (content-relative indices).
    pub opening: Vec<u64>,
    /// Per-second hashes of the closing window (window-local indices).
    pub closing: Vec<u64>,
    /// The closing window's extracted length. Credits map to content time as
    /// `duration − window_len + local`.
    pub credits_window_len: u32,
}

/// What the detector found. All per-episode vectors are parallel to the input
/// signals; credits are already mapped to content time, and `confidence` is the
/// mean consensus agreement (0–1), a diagnostic stored on markers, never gated.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetectionOutcome {
    pub intros: Vec<Option<Interval>>,
    pub credits: Vec<Option<Interval>>,
    pub confidence: f64,
    pub diagnostics: DetectionDiagnostics,
}

/// Run bounds, per-position votes and variant clusters from one consensus pass.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetectionDiagnostics {
    /// `(episode ordinal, start, end)` per episode with an intro run.
    pub intro_runs: Vec<(usize, usize, usize)>,
    /// `(episode ordinal, start, end)` per episode with a credits run.
    pub credits_runs: Vec<(usize, usize, usize)>,
    pub votes: Vec<usize>,
    pub intro_clusters: Vec<Vec<usize>>,
    pub credits_clusters: Vec<Vec<usize>>,
    /// Fraction of episodes in qualifying clusters — the classification prior.
    pub intro_coverage: f64,
    pub credits_coverage: f64,
    /// Per-episode rejection reason, parallel to the input signals; `None`
    /// means a qualifying run was produced. Diagnostic only.
    pub intro_rejections: Vec<Option<RejectionReason>>,
    pub credits_rejections: Vec<Option<RejectionReason>>,
}

/// Why a window produced no marker for an episode. It exists so the corpus
/// pass can score recall per failure class, and is never read by any gate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectionReason {
    /// The season had fewer than `min_episodes` analyzable episodes, so audio
    /// consensus never ran (structural credits may still run).
    BelowSeasonFloor,
    /// The episode's variant group was below the episode floor. Two episodes
    /// sounding similar is not consensus, and neither is a sub-floor shared
    /// fragment (12 s at the 15 s floor).
    GroupBelowFloor,
    /// A shared run existed but was shorter than the detector's `min_run_len`.
    RunTooShort,
    /// The run's hashes were all identical (digital silence) — no evidence of
    /// shared content.
    TrivialRun,
    /// No long shared segment with any qualifying group.
    NoSharedSegment,
    /// The episode sat in a qualifying group but produced no qualifying run
    /// (truncated extraction or offset-incompatible window).
    NoRunInGroup,
    /// Qualifying runs existed but season coverage fell below
    /// `min_season_coverage` — a recurring segment is not necessarily an intro.
    SeasonCoverage,
    /// Orchestration-level: the item had no probe result.
    NoProbe,
    /// Orchestration-level: the episode is shorter than the 60 s analysis floor.
    TooShort,
    /// Orchestration-level: a window extraction failed. The episode degrades to
    /// non-voting and never fails the season.
    ExtractionFailed,
    /// Structural: no black-frame run reached the minimum length inside the
    /// credits window.
    StructuralNoBlackRun,
    /// Structural: a qualifying black run existed but ended too far from the
    /// file end (the end-anchor gate).
    StructuralEndAnchor,
    /// Structural: the black-frame scan itself failed, leaving the episode
    /// without a structural fallback.
    StructuralScanFailed,
}

const PCM_SAMPLE_RATE: usize = 8000;
const FRAME_SAMPLES: usize = PCM_SAMPLE_RATE; // 1 s
const FFT_SIZE: usize = 512;
const SUB_WINDOW: usize = 512;
const SUB_HOP: usize = 470;
const SUB_COUNT: usize = (FRAME_SAMPLES - SUB_WINDOW) / SUB_HOP + 1;
/// Public so the prototype hash variants build on the same energy grid.
pub const BAND_COUNT: usize = 24;

/// 24 log-spaced band ranges over FFT bins 2..=255 (DC and Nyquist excluded).
fn band_ranges() -> &'static [(usize, usize)] {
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

#[derive(Debug, Clone, Copy, Default)]
struct Complex {
    pub re: f64,
    pub im: f64,
}

/// Iterative radix-2 Cooley–Tukey FFT, in place; `buffer.len` must be a power
/// of two. Hand-rolled because a fixed 512-point transform doesn't earn a crate.
fn fft_radix2(buffer: &mut [Complex]) {
    let n = buffer.len();
    debug_assert!(n.is_power_of_two());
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
                let next_re = w_re * step_re - w_im * step_im;
                let next_im = w_re * step_im + w_im * step_re;
                w_re = next_re;
                w_im = next_im;
            }
        }
        len <<= 1;
    }
}

/// Mean log band energy per one-second frame — the hash input. Public so
/// prototype hash variants reuse the energy grid instead of re-deriving the FFT.
pub fn frame_log_energies(pcm: &[u8]) -> Vec<Vec<f64>> {
    // The runner always decodes 8 kHz little-endian s16, so the byte stream is
    // even-length; `as_chunks` drops a trailing partial byte that cannot occur.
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

/// Fingerprint mono s16le 8 kHz PCM into one 45-bit hash per second: 23
/// spectral-slope bits (band b vs b−1) plus 22 curvature bits (the spectrum's
/// second derivative). Spectral-only is deliberate — temporal bits were fragile
/// under per-episode mixing and made otherwise shared intros miss.
pub fn fingerprint_pcm(pcm: &[u8]) -> Vec<u64> {
    let frames = frame_log_energies(pcm);

    frames
        .iter()
        .map(|l| {
            let mut hash = 0u64;
            // Spectral-shape bits (slope sign), the most encoding-robust.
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

/// Alignment offset search range for the closing window, cold-open guard,
/// minimum agreeing run length and gap tolerance — tunable prototype constants.
/// The opening window is aligned over its whole length because a cold open or
/// recap can push the intro anywhere in it; the closing window is end-anchored,
/// and a wide search there could lock onto mid-window shared scenes instead of
/// the credits.
const CLOSING_ALIGN_RANGE: i64 = 15;
/// Window-local positions excluded from consensus voting at the start of a
/// scan. It is 0 because the spectral-only hash is full-strength from frame 0,
/// so a start-of-episode intro must be detectable from 0.
const COLD_OPEN_GUARD: usize = 0;
/// The agreeing-run floor for audio consensus: 15 s, short enough to keep
/// 16–17 s title cards and long enough to reject stings and short recurring
/// non-intro content. Anything below 15 s is unsupported by design.
const MIN_RUN_LEN: usize = 15;
const GAP_TOLERANCE: usize = 5;

/// Popcount of the XOR of two hashes — how many fingerprint bits disagree
/// between two seconds of audio. A pair counts as the same second when this is
/// ≤ `match_tolerance`; re-encoding perturbs a few bits, so equality never holds.
fn hamming(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

/// All-pairs best alignment offsets, with no fixed reference so a double-length
/// or recap-heavy episode cannot anchor the consensus. `offsets[i][j]` aligns
/// the hashes of `j` onto `i`: `H_j[t + offsets[i][j]] ≈ H_i[t]`; the returned
/// run lengths are the input to variant clustering.
///
/// Alignment is per pair (`min(len_i, len_j)`): one truncated extraction must
/// not collapse every pair's scan range and blind the season. Each offset is
/// scored by its longest agreeing run, matches breaking ties, because an intro
/// is one long block while coincidental similarity is scattered.
fn align_hashes(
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

/// Digital silence fingerprints to a constant hash, so a uniform run proves
/// nothing about shared content and must not masquerade as an intro.
fn trivial_run(hashes: &[u64], start: usize, end: usize) -> bool {
    let first = hashes[start];
    hashes[start..end].iter().all(|&h| h == first)
}

/// Accept a candidate run `[start, end)`, whose span may include internal
/// consensus holes, or drop the votes it collected when it fails the length or
/// triviality gate. `qual_count` is the number of qualifying positions (fewer
/// than the span when holes were bridged); on reject the episode's rejection
/// slot is set only when no stronger outcome is already recorded.
#[allow(clippy::too_many_arguments)] // internal helper; the args are the run's full context
fn accept_run(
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

/// Disjoint episode groups where every pair shares a long agreeing run, via
/// union-find over the pairwise longest-run matrix. One group shares a recurring
/// segment; different groups share nothing long enough to count.
fn union_find_groups(n: usize, edge: impl Fn(usize, usize) -> bool) -> Vec<Vec<usize>> {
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
struct RunDetection {
    /// Per-episode `(ordinal, start, end)` runs, window-local seconds; `end` is
    /// the last qualifying position + 1.
    pub runs: Vec<(usize, usize, usize)>,
    /// `(vote count, cluster size)` per qualifying position inside accepted
    /// runs. Cluster size lets confidence normalize by `(cluster − 1)` rather
    /// than the whole season.
    pub votes: Vec<(usize, usize)>,
    /// Mean per-position agreement within each run's cluster.
    pub confidence: f64,
    /// The variant groups this detection was computed over, clustered by mutual
    /// long-run agreement. Diagnostic surface for the lab binary only.
    pub clusters: Vec<Vec<usize>>,
    /// Fraction of the season covered by qualifying (≥ `min_episodes`)
    /// clusters — the classification prior. Runs are dropped below the caller's
    /// `min_season_coverage`: a musical sting in 6/30 episodes is real
    /// repetition but not an intro.
    pub coverage: f64,
    /// Per-episode outcome, parallel to the input hashes: `None` means a run
    /// was accepted, `Some` says why this window produced nothing.
    pub outcomes: Vec<Option<RejectionReason>>,
}

/// Consensus gate scoped to variant clusters: episodes split into groups by
/// mutual long-run agreement, then each group of ≥ `min_episodes` gates on its
/// own members — a position counts when at least `ceil(ratio × (c−1))` of the
/// other members match there (floor 2). Per-cluster gating finds minority
/// variants that a season-wide threshold washes out; runs may bridge up to
/// `GAP_TOLERANCE` consecutive non-qualifying positions.
fn find_repeating_run(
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

    // Variant clustering: pairs sharing a run of at least `min_run_len` form an
    // edge; unrelated pairs never do.
    let groups = union_find_groups(n, |i, j| best_runs[i][j] >= min_run_len);
    out.clusters = groups.clone();

    for members in groups {
        let c = members.len();
        if c < min_episodes {
            // A real group below the consensus floor, unlike a singleton: an
            // episode with no edge to anyone shares nothing at all
            // (NoSharedSegment), a different corpus diagnosis.
            if c >= 2 {
                for &i in &members {
                    if out.outcomes[i] == Some(RejectionReason::NoSharedSegment) {
                        out.outcomes[i] = Some(RejectionReason::GroupBelowFloor);
                    }
                }
            }
            // A two-episode shared segment is not consensus.
            continue;
        }
        let required = ((consensus_ratio * (c as f64 - 1.0)).ceil().max(2.0)) as usize;
        for &i in &members {
            let mut run_start: Option<usize> = None;
            let mut last_qual: Option<usize> = None;
            let mut gap: usize = 0;
            let mut qual_count: usize = 0;
            // Scan the episode's own window. Per-member bounds exclude members
            // with no counterpart at `t`, so a truncated window degrades to
            // non-voting without collapsing the others' scan range.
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
                        // Bridge exhausted — close at the last qualifying
                        // position. The pair is taken as one option so an
                        // invariant break skips this close instead of panicking.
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
                // (truncated window or offset-incompatible content).
                out.outcomes[i] = Some(RejectionReason::NoRunInGroup);
            }
        }
    }
    // Precision-first product invariant: intros and credits are a season-level
    // property, so a season whose qualifying clusters cover less than
    // `min_season_coverage` gets nothing — never show a wrong skip. Pilots,
    // finales and specials legitimately lack them, and a segment recurring in a
    // minority of episodes (a sting, a shared flashback) is not an intro.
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
        // Episodes that did produce a run had it taken away by the coverage
        // prior — record that distinctly from never having one.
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

/// The default detector; replaceable through the trait.
#[derive(Debug, Clone)]
pub struct SimilarityDetector {
    pub consensus_ratio: f64,
    pub min_episodes: usize,
    /// Hamming bound for "the same second of audio" — re-encoded copies differ
    /// by a handful of fingerprint bits, never zero.
    pub match_tolerance: u32,
    /// A window's clusters must together cover at least this fraction of the
    /// season to earn the label (classification prior).
    pub min_season_coverage: f64,
    /// Minimum agreeing-run length for consensus — the corpus A/B knob.
    /// Production keeps `MIN_RUN_LEN`; the eval harness overrides the floor.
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

    /// Override the agreeing-run floor — the corpus A/B surface. The production
    /// default stays `MIN_RUN_LEN`.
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
        // Intro positions vary with the cold open, so search the whole opening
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

        // Credits runs are window-local; `credits_window_len` is the bound that
        // keeps short episodes from producing negative timestamps.
        let mut credits_out: Vec<Option<Interval>> = vec![None; n];
        for &(i, start, end) in &credits.runs {
            let window_len = signals[i].credits_window_len as f64;
            let offset = signals[i].duration_seconds - window_len;
            credits_out[i] = Some(Interval {
                start_seconds: offset + start as f64,
                end_seconds: offset + end as f64,
            });
        }

        // Confidence normalizes votes by `(cluster_size − 1)`, so a minority
        // variant's agreement is not diluted by episodes that don't share it.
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

/// Deterministic 64-bit FNV-1a hash of a string, used for the marker-analysis
/// episode-set fingerprint. Unlike `DefaultHasher` it does not salt per process.
pub fn stable_hash(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(test)]
mod detection_tests {
    use super::*;

    fn pcm_of(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    /// A one-second frame of silence, then one of 440 Hz tone — two distinct hashes.
    fn two_frames() -> Vec<u8> {
        let mut pcm = vec![0i16; FRAME_SAMPLES];
        let mut frames = pcm_of(&pcm);
        for (i, sample) in pcm.iter_mut().enumerate() {
            *sample =
                (32767.0 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / 8000.0).sin()) as i16;
        }
        frames.extend(pcm_of(&pcm));
        frames
    }

    #[test]
    fn fft_impulse_is_flat_and_sine_peaks() {
        // Impulse → constant magnitude across bins.
        let mut impulse = vec![Complex::default(); 8];
        impulse[0].re = 1.0;
        fft_radix2(&mut impulse);
        let mags: Vec<f64> = impulse
            .iter()
            .map(|c| (c.re * c.re + c.im * c.im).sqrt())
            .collect();
        for m in &mags {
            assert!(
                (m - 1.0).abs() < 1e-9,
                "impulse should be flat, got {mags:?}"
            );
        }

        // A pure sine at bin k=2 of an 8-point FFT → energy concentrated there.
        let mut sine = vec![Complex::default(); 8];
        for (i, c) in sine.iter_mut().enumerate() {
            c.re = (2.0 * std::f64::consts::PI * 2.0 * i as f64 / 8.0).sin();
        }
        fft_radix2(&mut sine);
        let mut max_bin = 0usize;
        let mut max_mag = 0.0f64;
        for (b, c) in sine.iter().enumerate() {
            let m = (c.re * c.re + c.im * c.im).sqrt();
            if m > max_mag {
                max_mag = m;
                max_bin = b;
            }
        }
        assert_eq!(max_bin, 2, "sine at bin 2 should peak at bin 2");
    }

    #[test]
    fn fingerprint_is_deterministic_and_discriminates() {
        let frames = two_frames();
        let a = fingerprint_pcm(&frames);
        let b = fingerprint_pcm(&frames);
        assert_eq!(a, b, "same PCM must produce identical hashes");
        assert_eq!(a.len(), 2);
        assert_ne!(a[0], a[1], "silence and tone must differ");
        assert_eq!(fingerprint_pcm(&[]), Vec::<u64>::new());
        assert!(fingerprint_pcm(&[0u8; 100]).is_empty());
    }

    /// Every episode shares a 40-second intro at a slightly different offset.
    /// Hashes key on content position so shared content matches and per-episode
    /// noise never votes.
    fn sequences_with_shared_run() -> Vec<Vec<u64>> {
        // 200 positions; the shared run occupies 100..140 shifted by the offset.
        let offsets = [0i64, 3, -4, 7];
        offsets
            .iter()
            .map(|&off| {
                let mut seq = Vec::new();
                let mut seed =
                    0x9e37_79b9_7f4a_7c15u64 ^ (off as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                for t in 0..200usize {
                    let in_run = (t as i64 + off) >= 100 && (t as i64 + off) < 140;
                    // Deterministic per-episode noise outside the run, an
                    // identical content-position hash inside it.
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    seq.push(if in_run {
                        0xABCD_0000_0000_0000 | ((t as i64 + off) as u64)
                    } else {
                        seed
                    });
                }
                seq
            })
            .collect()
    }

    #[test]
    fn find_repeating_run_finds_the_shared_segment() {
        let hashes = sequences_with_shared_run();
        let res = find_repeating_run(&hashes, 0.6, 8, 199, 3, 0.5, MIN_RUN_LEN);
        let (runs, votes) = (res.runs, res.votes);
        // Every episode has a run; consensus spans the shared segment.
        assert_eq!(runs.len(), hashes.len());
        for (i, start, end) in &runs {
            let off = [0i64, 3, -4, 7][*i];
            let expect_start = (100 - off) as usize;
            let expect_end = (140 - off) as usize;
            assert!(
                (*start as i64 - expect_start as i64).abs() <= 1,
                "episode {i}: start {start} vs {expect_start}"
            );
            assert!(
                (*end as i64 - expect_end as i64).abs() <= 1,
                "episode {i}: end {end} vs {expect_end}"
            );
        }
        assert!(!votes.is_empty());
        assert!(
            votes.iter().all(|&(v, _)| v >= 3),
            "4 episodes → 3 other votes required"
        );
    }

    #[test]
    fn find_repeating_run_rejects_noise_and_short_runs() {
        // Unrelated sequences → no run.
        let mut seed = 42u64;
        let random: Vec<Vec<u64>> = (0..4)
            .map(|_| {
                (0..200)
                    .map(|_| {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        seed
                    })
                    .collect()
            })
            .collect();
        assert!(
            find_repeating_run(&random, 0.6, 8, 199, 3, 0.5, MIN_RUN_LEN)
                .runs
                .is_empty()
        );

        // A shared run shorter than MIN_RUN_LEN → rejected.
        let short: Vec<Vec<u64>> = (0..4)
            .map(|ep| {
                let mut seed = 42u64 ^ (ep as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                (0..200)
                    .map(|t| {
                        if (35..47).contains(&t) {
                            // 12 s of shared content — varies per position so
                            // it is only rejected for being too short.
                            0xABCD_0000_0000_0000 | t as u64
                        } else {
                            seed ^= seed << 13;
                            seed ^= seed >> 7;
                            seed ^= seed << 17;
                            seed
                        }
                    })
                    .collect()
            })
            .collect();
        assert!(
            find_repeating_run(&short, 0.6, 8, 199, 3, 0.5, MIN_RUN_LEN)
                .runs
                .is_empty()
        );
    }

    #[test]
    fn find_repeating_run_bridges_short_consensus_holes() {
        // A shared intro with a 4 s per-episode difference in the middle must be
        // reported as ONE run spanning the hole — Example Title's 26 s intro
        // otherwise splits into [0,11]+[16,26] and never reaches `MIN_RUN_LEN`.
        let offsets = [0i64, -2, -1, -4];
        let hashes: Vec<Vec<u64>> = offsets
            .iter()
            .map(|&off| {
                let mut seq = Vec::new();
                let mut seed =
                    0x9e37_79b9_7f4a_7c15u64 ^ (off as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                for t in 0..200usize {
                    let content = t as i64 + off;
                    // Shared content on both sides of a 4 s hole [30, 34);
                    // inside the hole every episode has its own noise.
                    let shared = (0..30).contains(&content) || (34..60).contains(&content);
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    seq.push(if shared {
                        0xABCD_0000_0000_0000 | (content as u64)
                    } else {
                        seed
                    });
                }
                seq
            })
            .collect();
        let res = find_repeating_run(&hashes, 0.6, 8, 199, 3, 0.5, MIN_RUN_LEN);
        let (runs, votes) = (res.runs, res.votes);
        assert_eq!(runs.len(), 4);
        for (i, start, end) in &runs {
            let off = offsets[*i];
            let expect_start = (0 - off).max(COLD_OPEN_GUARD as i64) as usize;
            let expect_end = (60 - off) as usize;
            assert_eq!(*start, expect_start, "episode {i} start");
            assert_eq!(*end, expect_end, "episode {i} end spans the hole");
        }
        assert!(votes.iter().all(|&(v, _)| v >= 3));
    }

    #[test]
    fn find_repeating_run_detects_intro_starting_at_zero() {
        // A 60 s intro that begins at 0:00. With `COLD_OPEN_GUARD` at 0 the
        // run starts at 0 — the guard must never blind the detector to
        // start-of-episode intros. Episode 0 is the latest-starting one, so
        // every member has a counterpart at its t=0.
        let offsets = [0i64, -2, -1, -4];
        let hashes: Vec<Vec<u64>> = offsets
            .iter()
            .map(|&off| {
                let mut seq = Vec::new();
                let mut seed =
                    0x9e37_79b9_7f4a_7c15u64 ^ (off as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                for t in 0..200usize {
                    let in_run = (t as i64 + off) >= 0 && (t as i64 + off) < 60;
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    seq.push(if in_run {
                        0xABCD_0000_0000_0000 | ((t as i64 + off) as u64)
                    } else {
                        seed
                    });
                }
                seq
            })
            .collect();
        let res = find_repeating_run(&hashes, 0.6, 8, 199, 3, 0.5, MIN_RUN_LEN);
        let (runs, votes) = (res.runs, res.votes);
        assert_eq!(runs.len(), 4);
        for (i, start, end) in &runs {
            let off = offsets[*i];
            let expect_start = (0 - off).max(COLD_OPEN_GUARD as i64) as usize;
            let expect_end = (60 - off) as usize;
            assert_eq!(*start, expect_start, "episode {i} start");
            assert_eq!(*end, expect_end, "episode {i} end");
        }
        assert!(votes.iter().all(|&(v, _)| v >= 3));
    }

    #[test]
    fn find_repeating_run_rejects_trivial_constant_runs() {
        // Digital silence fingerprints to a constant hash — a long shared
        // constant run must not be reported as an intro.
        let silence: Vec<Vec<u64>> = (0..4)
            .map(|ep| {
                let mut seq = vec![0u64; 200];
                // Per-episode lead-in noise before the constant region, so the
                // constant region is the only consensus candidate.
                let mut seed = 42u64 ^ (ep as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                for (_t, slot) in seq.iter_mut().enumerate().take(30) {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    *slot = seed;
                }
                seq
            })
            .collect();
        assert!(
            find_repeating_run(&silence, 0.6, 8, 199, 3, 0.5, MIN_RUN_LEN)
                .runs
                .is_empty()
        );
    }

    #[test]
    fn find_repeating_run_handles_wide_intro_offset_variation() {
        // Cold-open lengths vary: the same 50 s intro sits at 0 s / 59 s /
        // 139 s across episodes, and whole-window alignment must still find it.
        let intro_positions = [0i64, 59, 139];
        let hashes: Vec<Vec<u64>> = intro_positions
            .iter()
            .map(|&pos| {
                let mut seq = Vec::new();
                let mut seed =
                    0x9e37_79b9_7f4a_7c15u64 ^ (pos as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
                for t in 0..300usize {
                    let content = t as i64 - pos;
                    let in_run = (0..50).contains(&content);
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    seq.push(if in_run {
                        0xABCD_0000_0000_0000 | (content as u64)
                    } else {
                        seed
                    });
                }
                seq
            })
            .collect();
        let res = find_repeating_run(&hashes, 0.6, 8, 299, 3, 0.5, MIN_RUN_LEN);
        let (runs, votes) = (res.runs, res.votes);
        assert_eq!(runs.len(), 3);
        for (i, start, end) in &runs {
            let pos = intro_positions[*i];
            let expect_start = pos as usize;
            let expect_end = pos as usize + 50;
            assert_eq!(*start, expect_start, "episode {i} start");
            assert_eq!(*end, expect_end, "episode {i} end");
        }
        assert!(votes.iter().all(|&(v, _)| v >= 2));
    }

    /// A synthetic episode sequence: a shared run keyed to `pattern`, with
    /// per-episode noise everywhere else.
    fn variant_sequence(ep: usize, pattern: u64, run_start: usize, run_end: usize) -> Vec<u64> {
        let mut seq = Vec::new();
        let mut seed =
            0x9e37_79b9_7f4a_7c15u64 ^ (ep as u64).wrapping_mul(0x517c_c1b7_2722_0a95) ^ pattern;
        for t in 0..200usize {
            let in_run = t >= run_start && t < run_end;
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seq.push(if in_run { pattern | (t as u64) } else { seed });
        }
        seq
    }

    #[test]
    fn variant_clustering_finds_minority_intro_groups() {
        // A 3+3 split: episodes 0-2 share intro A, 3-5 share intro B at the same
        // positions. A season-wide gate needs 3 votes while each group gets only
        // 2, so both variants would be washed out; per-cluster gating must find
        // both.
        let hashes: Vec<Vec<u64>> = (0..6)
            .map(|ep| {
                let pattern = if ep < 3 { 0xAAAA_AAAA } else { 0x5555_5555 };
                variant_sequence(ep, pattern, 50, 90)
            })
            .collect();
        let res = find_repeating_run(&hashes, 0.5, 8, 199, 3, 0.5, MIN_RUN_LEN);
        let (runs, votes) = (res.runs, res.votes);

        assert_eq!(runs.len(), 6, "every episode of both variants gets a run");
        for (i, start, end) in &runs {
            assert_eq!(*start, 50, "episode {i} run start");
            assert_eq!(*end, 90, "episode {i} run end");
        }
        // Votes are per-cluster: 2 of the 2 other members (cluster size 3),
        // below the season-wide threshold of 3, yet accepted.
        assert!(!votes.is_empty());
        assert!(
            votes.iter().all(|&(v, c)| v == 2 && c == 3),
            "per-cluster votes (2 of 3), not season-wide"
        );
        assert!(
            (res.confidence - 1.0).abs() < 1e-9,
            "confidence normalizes by cluster size: 2/(3-1) = 1.0"
        );
        assert!((res.coverage - 1.0).abs() < 1e-9);
    }

    #[test]
    fn variant_clustering_rejects_below_floor_groups() {
        // The floor applies per cluster: a 2-episode group is "these two sound
        // similar", not consensus, so only the 3-episode group may emit markers.
        let hashes: Vec<Vec<u64>> = (0..5)
            .map(|ep| {
                let pattern = if ep < 2 { 0xAAAA_AAAA } else { 0x5555_5555 };
                variant_sequence(ep, pattern, 50, 90)
            })
            .collect();
        let res = find_repeating_run(&hashes, 0.5, 8, 199, 3, 0.5, MIN_RUN_LEN);
        let (runs, votes) = (res.runs, res.votes);

        let mut by_episode = [false; 5];
        for &(i, start, end) in &runs {
            by_episode[i] = true;
            assert_eq!(start, 50);
            assert_eq!(end, 90);
        }
        assert!(
            by_episode[2] && by_episode[3] && by_episode[4],
            "3-episode variant group gets markers"
        );
        assert!(
            !by_episode[0] && !by_episode[1],
            "2-episode group is below the consensus floor"
        );
        assert!(votes.iter().all(|&(v, c)| v == 2 && c == 3));
        // Coverage counts only qualifying clusters, so the sub-floor pair does
        // not count: 3/5, not 5/5.
        assert!(
            (res.coverage - 0.6).abs() < 1e-9,
            "coverage = qualifying 3-group only: 3/5"
        );
        // Rejection reasons are recorded for the corpus pass: the sub-floor
        // pair is GroupBelowFloor, the qualifying group has runs (None).
        assert_eq!(res.outcomes[0], Some(RejectionReason::GroupBelowFloor));
        assert_eq!(res.outcomes[1], Some(RejectionReason::GroupBelowFloor));
        assert!(res.outcomes[2..].iter().all(Option::is_none));
    }

    #[test]
    fn season_coverage_rejects_minority_recurring_musical() {
        // The false-positive shape: 6 of 30 episodes share a genuine recurring
        // segment, a theme-musical sting, while the other 24 are unrelated. The
        // repetition is real but not an intro: coverage 6/30 = 0.2 < 0.5, so the
        // window emits nothing.
        let hashes: Vec<Vec<u64>> = (0..30)
            .map(|ep| {
                if ep < 6 {
                    variant_sequence(ep, 0xAAAA_AAAA, 50, 90)
                } else {
                    // Pure per-episode noise: no structured region anywhere.
                    let mut seed =
                        0x9e37_79b9_7f4a_7c15u64 ^ (ep as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
                    (0..200)
                        .map(|_| {
                            seed ^= seed << 13;
                            seed ^= seed >> 7;
                            seed ^= seed << 17;
                            seed
                        })
                        .collect()
                }
            })
            .collect();
        let res = find_repeating_run(&hashes, 0.5, 8, 199, 3, 0.5, MIN_RUN_LEN);
        assert!(
            res.runs.is_empty(),
            "a minority recurring segment must not earn the intro label"
        );
        assert!(res.votes.is_empty());
        assert!((res.coverage - 6.0 / 30.0).abs() < 1e-9, "coverage = 6/30");
        assert_eq!(res.confidence, 0.0);
        // The six sting episodes had a run the coverage prior took away; the 24
        // others share nothing. Both outcomes are recorded distinctly.
        assert_eq!(res.outcomes[0], Some(RejectionReason::SeasonCoverage));
        assert_eq!(res.outcomes[5], Some(RejectionReason::SeasonCoverage));
        assert_eq!(res.outcomes[6], Some(RejectionReason::NoSharedSegment));
        assert_eq!(res.outcomes[29], Some(RejectionReason::NoSharedSegment));
    }

    #[test]
    fn season_coverage_keeps_full_season_coverage() {
        // Every episode shares one intro, so coverage is 1.0 ≥ 0.5 and runs are
        // kept with full votes.
        let hashes: Vec<Vec<u64>> = (0..8)
            .map(|ep| variant_sequence(ep, 0xAAAA_AAAA, 50, 90))
            .collect();
        let res = find_repeating_run(&hashes, 0.5, 8, 199, 3, 0.5, MIN_RUN_LEN);
        assert_eq!(res.runs.len(), 8, "every episode gets a run");
        assert!((res.coverage - 1.0).abs() < 1e-9);
        assert!(res.confidence > 0.0);
    }

    /// A `len`-frame window with a shared region and per-episode noise elsewhere;
    /// the variable-length variant of `variant_sequence`.
    fn outro_sequence(ep: usize, run_start: usize, run_end: usize, len: usize) -> Vec<u64> {
        let mut seq = Vec::with_capacity(len);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64
            ^ (ep as u64).wrapping_mul(0x517c_c1b7_2722_0a95)
            ^ 0xAAAA_AAAA;
        for t in 0..len {
            let in_run = t >= run_start && t < run_end;
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seq.push(if in_run {
                0xAAAA_AAAA | (t as u64)
            } else {
                seed
            });
        }
        seq
    }

    #[test]
    fn truncated_window_does_not_blind_season_consensus() {
        // Three episodes share an outro at window-local [240, 285]; a fourth's
        // closing window is truncated to 40 frames by a partial extraction
        // (ffmpeg returns what it decoded, with no error). Per-pair alignment
        // must keep the intact episodes' consensus working while the corrupt
        // episode degrades to non-voting instead of poisoning the season.
        let hashes: Vec<Vec<u64>> = (0..4)
            .map(|ep| {
                let mut seq = outro_sequence(ep, 240, 285, 300);
                if ep == 3 {
                    seq.truncate(40); // the partial extraction
                }
                seq
            })
            .collect();
        let res = find_repeating_run(&hashes, 0.5, 8, 199, 3, 0.5, MIN_RUN_LEN);
        let (runs, votes) = (res.runs, res.votes);
        assert_eq!(runs.len(), 3, "the 3 intact episodes detect the outro");
        for (i, start, end) in &runs {
            assert!(*i < 3, "corrupt episode must not vote or emit a marker");
            assert_eq!(*start, 240, "episode {i} outro start");
            assert_eq!(*end, 285, "episode {i} outro end");
        }
        assert!(votes.iter().all(|&(v, c)| v == 2 && c == 3));
        assert!(
            (res.coverage - 0.75).abs() < 1e-9,
            "qualifying cluster = the 3 intact episodes: 3/4"
        );
        // The truncated episode never formed an edge — its shared content lies
        // beyond its 40-frame window — so it reads NoSharedSegment rather than
        // NoRunInGroup, which requires being in a qualifying group.
        assert!(res.outcomes[..3].iter().all(Option::is_none));
        assert_eq!(res.outcomes[3], Some(RejectionReason::NoSharedSegment));
    }

    #[test]
    fn variant_clustering_keeps_large_majority_and_minority_groups() {
        // A 7-of-12 majority shares intro A and a 5-of-12 minority intro B, both
        // above the floor, so both must produce markers. A season-wide gate would
        // wash the minority out; the group sizes pin the vote scaling.
        let hashes: Vec<Vec<u64>> = (0..12)
            .map(|ep| {
                let pattern = if ep < 7 { 0xAAAA_AAAA } else { 0x5555_5555 };
                variant_sequence(ep, pattern, 50, 90)
            })
            .collect();
        let res = find_repeating_run(&hashes, 0.5, 8, 199, 3, 0.5, MIN_RUN_LEN);
        let (runs, votes) = (res.runs, res.votes);
        assert_eq!(runs.len(), 12, "every episode of both variants gets a run");
        for (i, start, end) in &runs {
            assert_eq!(*start, 50, "episode {i} run start");
            assert_eq!(*end, 90, "episode {i} run end");
        }
        // 40 qualifying positions × 12 episodes: the 7-episode group votes out
        // of 6 other members, the 5-episode group out of 4.
        assert_eq!(votes.len(), 40 * 12);
        assert!(
            votes
                .iter()
                .all(|&(v, c)| (v == 6 && c == 7) || (v == 4 && c == 5))
        );
        assert!((res.coverage - 1.0).abs() < 1e-9);
        assert!(res.outcomes.iter().all(Option::is_none));
    }

    #[test]
    fn season_coverage_allows_majority_recurring_non_intro() {
        // The monitored class: a recurring segment in more than half the season
        // is real repetition and passes the coverage prior, so it produces a run.
        // Deliberately not gated — a within-window position prior would cost
        // cold-open recall — and tracked by the eval corpus instead.
        let hashes: Vec<Vec<u64>> = (0..10)
            .map(|ep| {
                if ep < 6 {
                    variant_sequence(ep, 0xAAAA_AAAA, 50, 90)
                } else {
                    // Pure per-episode noise.
                    let mut seed =
                        0x9e37_79b9_7f4a_7c15u64 ^ (ep as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
                    (0..200)
                        .map(|_| {
                            seed ^= seed << 13;
                            seed ^= seed >> 7;
                            seed ^= seed << 17;
                            seed
                        })
                        .collect()
                }
            })
            .collect();
        let res = find_repeating_run(&hashes, 0.5, 8, 199, 3, 0.5, MIN_RUN_LEN);
        assert_eq!(res.runs.len(), 6, "majority recurring segment is detected");
        assert!((res.coverage - 0.6).abs() < 1e-9);
        for (ep, outcome) in res.outcomes.iter().take(6).enumerate() {
            assert!(outcome.is_none(), "episode {ep} has a run");
        }
        for (ep, outcome) in res.outcomes.iter().enumerate().take(10).skip(6) {
            assert_eq!(
                outcome,
                &Some(RejectionReason::NoSharedSegment),
                "episode {ep} shares nothing"
            );
        }
    }

    #[test]
    fn short_real_intro_below_min_run_rejected() {
        // The unsupported band below the floor: a genuine 12 s intro shared
        // across the season forms no edge at the 15 s default, so every episode
        // reads NoSharedSegment. The rejection is intentional — a sub-floor
        // fragment is closer to a sting than a title card — and lowering the
        // floor needs a scoped proposal with corpus numbers.
        let hashes: Vec<Vec<u64>> = (0..4)
            .map(|ep| variant_sequence(ep, 0xAAAA_AAAA, 0, 12))
            .collect();
        let res = find_repeating_run(&hashes, 0.5, 8, 199, 3, 0.5, MIN_RUN_LEN);
        assert!(res.runs.is_empty(), "12 s run must not pass the 15 s floor");
        assert!(
            res.outcomes
                .iter()
                .all(|o| *o == Some(RejectionReason::NoSharedSegment))
        );
    }

    #[test]
    fn min_run_len_knob_recovers_short_intros() {
        // The A/B surface: the same 16 s title card is thrown away at a 20 s
        // floor and recovered at the adopted 15 s floor.
        let hashes: Vec<Vec<u64>> = (0..4)
            .map(|ep| variant_sequence(ep, 0xAAAA_AAAA, 0, 16))
            .collect();
        let rejected = find_repeating_run(&hashes, 0.5, 8, 199, 3, 0.5, 20);
        assert!(
            rejected.runs.is_empty(),
            "16 s run rejected at the 20 s floor"
        );
        let recovered = find_repeating_run(&hashes, 0.5, 8, 199, 3, 0.5, 15);
        assert_eq!(
            recovered.runs.len(),
            4,
            "16 s run recovered at the 15 s floor"
        );
        for (i, start, end) in &recovered.runs {
            assert_eq!(*start, 0, "episode {i} run start");
            assert_eq!(*end, 16, "episode {i} run end");
        }
        assert!(recovered.outcomes.iter().all(Option::is_none));
    }

    #[test]
    fn refine_run_start_chains_backward_within_cap() {
        // A segment overlapping the run start extends it (Example Title E02: [160,265]
        // vs phase-1 start 183).
        assert_eq!(refine_run_start(&[(160.0, 265.0)], 183.0, 45.0, 2.0), 160.0);
        // Multi-segment chain with gaps ≤ 2 s merges to the earliest start.
        let segs = [(140.0, 150.0), (151.0, 160.0), (162.0, 183.0)];
        assert_eq!(refine_run_start(&segs, 183.0, 45.0, 2.0), 140.0);
        // A gap beyond the merge tolerance stops the chain.
        let segs = [(100.0, 110.0), (115.0, 130.0)];
        assert_eq!(refine_run_start(&segs, 150.0, 45.0, 2.0), 150.0);
        // The cap bounds a long black fade that reaches the run start.
        assert_eq!(refine_run_start(&[(50.0, 121.0)], 120.0, 45.0, 2.0), 75.0);
        // No segments, or a segment that doesn't reach the run start → unchanged.
        assert_eq!(refine_run_start(&[], 183.0, 45.0, 2.0), 183.0);
        assert_eq!(refine_run_start(&[(10.0, 20.0)], 183.0, 45.0, 2.0), 183.0);
        // A segment starting exactly at the run start is a no-op.
        assert_eq!(refine_run_start(&[(183.0, 200.0)], 183.0, 45.0, 2.0), 183.0);
    }

    #[test]
    fn detector_maps_credits_to_content_time_never_negative() {
        // Short episode: `window_len` is 100 s, so window-local runs map to
        // [100,...] — never negative.
        let signals = vec![EpisodeSignals {
            item_id: ItemId::new(),
            duration_seconds: 200.0,
            opening: vec![1, 2, 3],
            closing: vec![9, 9, 9, 9],
            credits_window_len: 100,
        }];
        let detector = SimilarityDetector::new(0.6, 1, 8, 0.5);
        // `min_episodes` is 1 here so it runs, but one episode has no consensus
        // partner, so the outcome is empty.
        let outcome = detector.detect(&signals);
        assert!(outcome.intros.iter().all(Option::is_none));
        assert!(outcome.credits.iter().all(Option::is_none));
    }
}
