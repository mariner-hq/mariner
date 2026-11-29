# Skip Intro / Credits Markers

Status: **Shipped** (MAR-045 — phase 1a/1b + 2A/2B + structural credits addendum; full design in `docs/plans/mar-045-skip-intro-credits.md`)

## What it does

Shows a **Skip Intro** / **Skip Credits** pill in the player when a real
marker exists for the current position — never a guess. The pill is a
function of the playhead (v1 feedback 2026-09-02): it appears a beat before
an intro starts and stays visible for the marker's **entire** range,
disappearing only when the playhead passes the marker's end — no countdown,
no auto-dismiss, never auto-skips. For credits it appears 30 s before the
outro starts and persists through the credits (the "T-30 heads-up").
Clicking (or pressing `s`) runs the deterministic skip seek (below) and
hides the pill for the current window, so a click can never leave it nagging
for repeat clicks (v1 retest 2026-09-03).

## Marker sources (three layers, D-2)

| Source | How it's produced | Precedence |
|---|---|---|
| `embedded` | ffprobe chapters during probing; titles conservatively classified (`intro`, `credits`, `chapter`) | lowest |
| `detection` | background cross-episode audio analysis (2A/2B) + per-episode structural credits, fused (addendum) | middle |
| `manual` | admin-only override via `PUT /api/v1/items/{id}/markers` (admin-dashboard UI pending — removed from the item page, v1 feedback 2026-09-02) | highest — survives re-analysis |

Per kind (intro/credits), the player uses the highest-precedence row; manual
overrides replace rows of that kind regardless of source but are
non-destructive to other sources underneath (clear removes only the manual
layer).

## Detection

- **Audio consensus (D-6)**: per-season analysis — 1 s frames of mono 8 kHz
  PCM, a 45-bit spectral hash (band-slope + curvature signs, robust to
  per-episode mixing), tolerant cross-episode matching (Hamming ≤ 12),
  majority consensus (ratio 0.5, 2-vote floor) with longest-run alignment.
  Consensus is **variant-clustered** (B.11 step 4): episodes split into
  disjoint groups by mutual long-run agreement (`union_find_groups`, pairs
  must share ≥ 15 s), and each group ≥ `min_episodes_for_detection` runs the
  gate on its own members — a minority intro variant (e.g. 7/12 + 5/12
  split) no longer washes out. Runs are scanned from window position 0
  (the `COLD_OPEN_GUARD` is 0 since the class-1 spectral-only hash has no
  first-frame weakness), so a start-of-episode intro is marked from 0
  (13RW `[0,27]`, Vikings `[0,53]`, 11.21.63 E01 `[0,55]`). Confidence normalizes per cluster
  (votes / (cluster_size − 1)), so a minority group's strong agreement
  isn't diluted by episodes that don't share it. A **season-coverage
  classification prior** (`min_season_coverage`, default 0.5) then earns the
  label: the union of qualifying clusters must cover ≥ the threshold of the
  season's episodes, or the window emits nothing — recurring ≠ intro (the
  Al Haqaeb theme-musical sting covers 6/30 = 20% and is dropped; real
  intros cover 100%).
  Each season is one `marker_analysis` job on the shared on-demand queue
  (ADR-088): `subject` = season id, dedupe key `marker_analysis:<season>`,
  per-kind concurrency from `markers.max_concurrent`, and a 12 h wall-clock
  cap. The freshness fingerprint (episode id/mtime/size/duration) with a hard
  retry ceiling and backoff lives in the `marker_analysis` row, so the queue
  spends no automatic attempt budget; boot recovery requeues an interrupted
  run. Status via `GET /api/v1/libraries/{id}/markers-status` (admin —
  counters + failed rows); manual sweep via
  `POST /api/v1/admin/markers/analyze`.
- **Feed model — exactly trickplay (2026-08-31):** analysis is fed
  **on-demand** — the first `GET /items/{id}/markers` enqueues the item's
  season through the single freshness predicate (D-10) and reports
  `analysis_status` (`absent`/`pending` → the player polls 5 s × 12, like
  trickplay's 404 self-heal; `completed`/`failed` → terminal) — plus the
  **manual admin pass**. Scans never feed it. Politeness is item-aware: the
  season containing the item being watched is enqueued at
  `WATCHED_PRIORITY` and analyzes during playback; everything else parks
  until playback ends.
- **Structural credits (D-11..D-17, amended)**: a per-episode scan of the
  credits window for a sustained near-black run (ffmpeg `blackdetect`,
  `-skip_frame nokey` + `fps=1` for a bounded decode), gated by run length
  (≥ 25 s) **and** distance from the file end (≤ 120 s); among qualifying
  runs the one ending nearest the file end wins (end-anchored selection —
  credits are the last thing in an episode, so a long mid-window dark
  stretch must never outvote them). The run **start is refined** by a
  targeted full-decode probe (≤ 45 s back, same strict `pic_th`) that
  recovers text-dense early-credits frames the keyframe-sampled grid
  misses (13RW E02: real start 2977 vs phase-1 2997) without admitting
  dark scenes (they're 30–55 % black on the true grid — the threshold
  stays the FP guard). Catches credits whose music differs per episode —
  invisible to audio consensus.
  Audio and structural evidence are **fused** per episode (D-11 amendment,
  2026-09-01): overlapping/contiguous intervals merge into one marker
  (union), otherwise the longer interval wins — audio consensus can find
  only a *shared subset* of the credits (13RW's color-card tail, ~30 s of
  a 86–113 s credits block), so neither signal unconditionally wins.
  Provenance recorded in `detection_method` ('audio' | 'structural' |
  'fused'), never read by the player.

Corpus-validated against the owner's real library (B.12.5): 11.21.63 8/8,
13 Reasons Why 12/13, Al Haqaeb E24 (real short outro) caught, Al-Zeer and
Al Kherba FP-free; structural cost 0.1–0.9 s/episode after the `-skip_frame
nokey` + silence-off runtime fixes.

## Config (`[markers]`)

`enabled`, `auto_detect`, `max_concurrent`,
`max_shows_per_scan`, `intro/credits_scan_window_seconds`,
`intro/credits_window_fraction`, `min_episodes_for_detection`,
`consensus_ratio`, `fingerprint_tolerance`, `min_season_coverage`,
`max_analysis_attempts`,
`analysis_backoff_base_seconds`, and the structural block
(`auto_detect_structural`, `structural_min_run_seconds`,
`structural_end_anchor_seconds`, `structural_scan_fps`,
`structural_use_silence_hint`, `blackdetect_pic_th`, `blackdetect_refine_pic_th`,
`blackdetect_pix_th`).
Env surface: `MARINER_MARKERS__*`.

## Player UX

Eligibility resolved client-side (`web/src/features/player/hooks/use-skip-marker.ts`):
intro `[start−5, end]`; credits `[start−30, min(end, duration−0.5)]`. The
pill is visible across the whole window and hides when the playhead leaves it
(including passing the marker's end — a stale pill would seek backward);
re-entry after a real seek re-shows it.

Clicking seeks to the marker's end through the transport's **exact seek**
(`seekExact`, v1 retest 2026-09-03) — never the scrub-bar seek, which
voluntarily tolerates a +30 s band past the buffered edge: hls.js runs in
live-window mode (no ENDLIST until the transcode finishes), so a native
`currentTime` beyond the actually appended bytes snaps to whatever fragment
exists and the click lands short — the click-pushes-forward-in-batches bug.
The skip rules are therefore deterministic:

1. Target inside the appended bytes → native seek (exact).
2. Target past the buffered edge → the session restarts AT the target
   (media 0 == target, the mid-episode-resume mechanism — exact). Re-anchor
   targets are capped at `end − 1 s` (`HLS_END_RUNWAY_S`), so a
   credits-to-file-end skip lands one second before the end, the tail plays
   out and `ended` fires.

Near-end seeks stalled at loading for two days (v1 retest 2026-09-02/03);
the root cause was server-side, not the tail itself: a re-anchored session
that encodes the last seconds finishes quickly and exits 0, and the HLS
service's startup-failure grace mistook that successful completion for a
broken encoder — killing the session and churning the whole encoder-fallback
chain. Fixed in the HLS service: only a non-zero exit, or a clean exit that
never wrote the master playlist, falls back. The progress bar near-end scrub
uses the same capped re-anchor, so both surfaces can reach the end.

The pill only shows while the stream is ready — never while the player is
loading, preparing or buffering, where a click has no servable bytes to act
on (v1 retest). A click hides the pill for the current window (suppression),
so a landing inside the window never invites repeat clicks.

## Chapter browsing (MAR-070)

The same embedded chapter rows also power a **Chapters** tab in the player
settings drawer. Unlike skip markers (which need an `end_seconds` to offer a
skip), the tab lists every `chapter` row in start order with its title (or a
numbered fallback) and its start time, highlights the chapter containing the
playhead, and jumps on click through the same deterministic `seekExact` the
skip pill uses. Chapter titles are persisted from the ffprobe `tags.title`
(`media_markers.title`, nullable). The list is a read-only convenience over
the markers response — it filters to `kind === "chapter"` and never feeds the
skip resolver, so Skip Intro/Credits is unaffected.
