# Scanner & Enrichment Benchmarks

**Purpose (per ADR-009):** measure how well Mariner actually does on five axes,
**first (cold) scans, incremental scans, test data, real data, enrichment**, so
perf-sensitive changes are checked against recorded numbers before and after, never
guessed.

Micro-benchmarks for a single hot path, the filename parser, live in
`crates/mariner-bench/benches/` (criterion, report-only, never a merge gate).
Run them with `cargo bench -p mariner-bench --bench filename_parse`; the
baseline format and the scheduled workflow are described in
[testing.md](testing.md#criterion-micro-benchmarks). Numbers from a run belong
in this document, as above.

## Session pagination (2027-01-01)

In-memory SQLite, 100,000 synthetic sessions across 100 accounts, five
sessions per creation timestamp, no devices. Median of 15 first-page reads
of each SQLx listing query with `LIMIT 21 OFFSET 0`, including row retrieval:

| Query | Existing indexes | With session pagination indexes |
| --- | ---: | ---: |
| Admin | 34.861 ms | 0.030 ms |
| One account | 0.360 ms | 0.027 ms |

`EXPLAIN QUERY PLAN` removed `USE TEMP B-TREE FOR ORDER BY` in both cases.
These are local query measurements. They exclude HTTP, disk I/O, index
construction on upgrade and ongoing write costs.

## Web listing projection (2027-01-01)

Node 26.3.0, median of five runs appending 500 pages of 24 distinct IDs.
Each step projected the entire prefix and checked the visible count. The
original full deduplication pass took 85.0 ms cumulatively. Reusing the
identity set for unchanged prefixes took 2.8 ms. This isolates projection;
it excludes rendering, fetching and TanStack Query's cache maintenance.

The scanner regression check used `cargo run --bin mariner-bench` with
`--movies` pointing at 10,000 synthetic empty MKV files and `--db` pointing
at a fresh temporary database. The debug build inserted all 10,000 in
307 ms with zero issues, below the 3 s target. No enrichment or media
decoding was involved. This test does not measure idle server memory.

### Related movie candidate retrieval

On 2026-12-26, a single local unoptimized test run on Apple M5 took **2.26 ms**
for the seed and candidate queries (SQLite in memory, including signal decoding;
excluding setup, ranking, summary hydration and HTTP). Reproduce with
`cargo test -p mariner-db --lib related_movies_bound -- --nocapture`.
All 10,000 synthetic movies share one genre. The query returned 98 candidates:
96 genre hits plus one franchise and one lead hit outside that window.
In the restricted variant **9,996** movies are ineligible by grant, rating,
missing file or unusable title. They precede all three eligible matches in
the respective indexes. Retrieval took **35.28 ms** for the three matches
(one per lane), with the source excluded.
Both `EXPLAIN QUERY PLAN` outputs showed covering seeks on `idx_movie_franchise`,
`idx_person_affinity`, `idx_genre_affinity` and `idx_movie_billing`, one
temporary B-tree for bounded `DISTINCT`, and one ordering sort within the
franchise range to honor year overrides and put unknown dates last.
The test gates the plan and candidate count, not elapsed time. The maximum
window after visibility filtering and before deduplication is 64 franchise
hits, 5 × 64 billed cast hits and 8 × 96 genre hits. With a known origin,
32 of each genre's slots seek the same country (language if country is
unknown); overlap between those windows is deduplicated. Signal decoding and
ranking are bounded, but each seek can walk the entire matching index range
when few movies are eligible. Visible weak matches can still crowd out
stronger matches beyond those windows.

The file-backed **authenticated route** on that machine took **300.10,
298.08 and 297.74 ms** for three consecutive in-process requests through
JSON decoding, excluding setup. This deliberately extreme fixture puts
the same 9,996 inaccessible movies in front of three visible results across
five shared leads and eight overlapping genres, with original country set.
Of 10,000 rows, 5,000 lack a grant, 4,994 exceed PG, one is missing and
one has a blank title. The four eligible rows are the source and one match
each for franchise, cast and genre.
Reproduce with `cargo test -p api --lib related_movies_dense_restricted_route -- --ignored --nocapture`.
The times measure repeated restricted index walks, ranking, reauthorization,
summary hydration and serialization, not network or production latency.

Separate file-backed measurements on the same fixture (milliseconds):

| Sample | Seed and candidate signals | Final authorization and hydration |
|---|---:|---:|
| 1 | 296.57 | 1.78 |
| 2 | 293.86 | 1.49 |
| 3 | 292.39 | 1.23 |

`cargo test -p mariner-db --lib related_movies_dense_restricted_snapshot -- --nocapture`
prints the full plan and timings. This isolates repository work, passing
the three IDs in fixture order without timing service ranking. SQLite used
one covering `idx_movie_franchise` search, five `idx_person_affinity` and
sixteen `idx_genre_affinity` searches (general and regional per genre).
Each probes items, libraries and metadata by key. Only the franchise sort
and bounded `DISTINCT` used temporary B-trees; SQLite materialized candidates,
not the visible catalog. Lead decoding used `idx_movie_billing`.

Retrieval dominates: in this sparse case all 22 ranges can run to the end,
rechecking the same movies. A follow-up could collect both genre quotas in
one ordered pass per genre, stopping once both fill or the range ends.
Use bounded keyset batches and the same visibility predicate and snapshot;
keep final reauthorization. Compare against the current early-stop behavior
on common unrestricted requests before adopting this approach.

**2026-12-29:** On a separate Linux host, the same unoptimized
authenticated route fixture took 594, 586 and 582 ms before the change and
332, 327 and 329 ms after it. The general window now retains up to 64 visible
IDs per genre. Below capacity, every regional match is already included, so
SQLite skips the second walk with a zero limit. Full windows retain the
independent 32-result regional search. The unrestricted single-genre fixture
without a regional filter took 2.96 ms before and 2.75 ms after (one sample
each). These synthetic measurements do not estimate production latency.

For write cost, in-memory SQLite 3.51.0 on the same host inserted 50,000
cast rows in **49.84 ms** with both additional cast indexes versus **30.08 ms**
without them (median of three fresh databases each). Apply all migrations
and the 10k fixture through its genre inserts, seed five people, then time
a single committed cross join of every item with every person at billing
order zero, using their concatenated ids as the credit key. For the control,
drop only `idx_person_affinity` and `idx_movie_billing` before timing in
the disposable database. This measures SQLite writes, not scanner throughput.

### Filename parser micro-benchmarks

Criterion medians, report-only. **Recorded 2026-11-29** on the dev sandbox
(AMD Ryzen 9 7900X, 24 threads, rustc 1.99.0) with
`cargo bench -p mariner-bench --bench filename_parse -- --save-baseline initial`;
median of 100 samples. Read same-machine before/after deltas only, the absolute
numbers say nothing about the production host.

| Case (`naming/parse_filename`) | Median |
|---|---|
| `movie/scene-release` (`Example Title.2010.1080p.BluRay.x264-GROUP.mkv`) | 1.449 µs |
| `movie/year-in-parent` (`Example Title (1999)/Example Title.mkv`) | 1.250 µs |
| `tv/nested-season` (`Example Title/Season 3/Example.Title.S03E07…mkv`) | 2.732 µs |
| `tv/flat-sxxeyy` (`Example Title/S01E04.2160p.WEB-DL.mkv`) | 1.701 µs |
| `music/track-number` (`In Rainbows/01 - 15 Step.flac`) | 0.217 µs |

The raw baseline (`target/criterion/naming_parse_filename/*/initial/estimates.json`)
is not committed; it is machine-specific and regenerated on demand.

**Re-run 2026-12-02** on the post-review worktree (same machine): medians were
1.500 µs, 1.265 µs, 2.739 µs, 1.680 µs, and 0.223 µs in the table's order,
within run-to-run noise of the recorded baseline.

---

## Setup & constraints

**Dev sandbox** (synthetic `mariner-bench` runs): local Linux box, release build,
dataset = **~6,200 real media files** (a movie library of ~1,100 and a TV library
of ~5,100) on HDD-backed storage.

**Production deployment (real-data runs):** the consumer compose deployment:

| Constraint | Value (compose) |
|---|---|
| CPU limit | 5 cores, results measured under a 5-core cap |
| Memory limit | 4G |
| GPU | VAAPI passthrough, HW encode/decode enabled (auto-detect) |
| Media | read-only NAS mount (HDD) |
| State | data volume → `/app/data` (DB + all caches) |
| Image | pinned release build |
| Enrichment (effective) | `max_concurrent=4`, `per_item_timeout_s=120`, probe concurrency 8, probe timeout 30 s |
| Trickplay | `max_concurrent=2`, interval 10 s, 320×180 thumbs |

All production runs happened inside these limits, do not compare them to the
synthetic dev-box numbers without accounting for the 5-core cap, HDD I/O, and the
VAAPI device.

---

## North-star targets

| Metric | Target | Status |
|--------|--------|--------|
| Full scan, 10k files | < 3 s | ✅ synthetic: ~6.2k files in 48 ms · prod: ~800-file library ≈ 50 s walk (HDD) |
| Incremental scan | ~0 (skip everything) | ✅ synthetic 44 ms, zero inserts · prod re-run guard proven (probe-if-missing: ~0.6 s for ~6.2k) |
| Enrichment stub (pipeline overhead) | < 5 ms/item | ⏳ not yet measured |
| Enrichment live (per-item, TMDb) | < 2 s/item | ⏳ not yet measured cleanly (production runs dominated by early matching bugs, see Real data) |
| Idle RAM | ~20 MB anon | ✅ measured: ~43 MiB anon post-teardown; ~500 MiB docker-stats = reclaimable page cache |

The rows above are the scan/enrichment north-star numbers. The viewer/operator
bars, HLS segments, seeking, idle RSS, the job queue, playback writes, and
the scan/enrichment error budget, are in
[Performance targets (O4)](#performance-targets-o4).

---

## Performance targets (O4)

The north-star table is about how fast a scan is. This section is the review
bar for what a **viewer** and an **operator** feel: playback latency, seek
latency, idle memory, the job queue, playback writes, and the error budget,
each with the exact measurement that produces its number.

**No cell in this section is a result presented as a target.** A `Current`
cell either points at a value recorded elsewhere in this doc (with the
section it came from) or says `not-yet-measured`. A target with no run behind
it says so instead of borrowing a number from another metric.

The measurement engine is the T8 load harness in
[`load/`](../load/README.md): it drives a **running** instance over HTTP and
writes one JSON + CSV artifact per run
(`load/results/<run-id>.csv`, columns
`scenario,op,requests,ok,expected,errors,errorRate,saturated,p50Ms,p95Ms,p99Ms,…`;
latency is time-to-first-byte). The harness is deliberately **not a CI gate**;
 a reviewer runs it by hand against an instance they own and records the
artifact. Bars below are review gates, not assertions the code enforces.

Two distinct things live in the artifact: the config's `thresholds` block
gates the **run totals** (that is what `passed` and the exit code reflect),
while a per-op bar such as O4.1 is read from that op's own row in the CSV.
Check the op row, not the totals row, for a per-op target.

### Targets

| # | Target | Bar | How it is measured | Current value | Status |
|---|---|---|---|---|---|
| O4.1 | HLS segment latency | p99 < 500 ms for **successful** (200) segment requests | `node load/run.mjs hls --config load/config.json --duration 120` → CSV row `hls,segment`. The bar applies only when that row's `errors` is `0`, so every latency sample is a 200. Cross-check: `/api/v1/metrics`, `mariner_http_request_duration_seconds_bucket{method="GET",route="/api/v1/hls/:session_id/*path",le="0.5"}` | none recorded | **not-yet-measured** |
| O4.2 | Seek-to-first-frame, server side | p95 < 2 s | `node load/run.mjs seek --config load/config.json --workers 8 --duration 90` → conservatively check **Σ p99** of `seek/hls.start` + `seek/hls.master` + `seek/hls.playlist` + `seek/hls.segment` < 2 s. Rigorous: a union bound over the four ops puts ≤ 4% of seeks above that sum, so the sum bounds the p95. It is the **server-side floor** of a seek (session start → first segment byte); client poll waits (`playlistPollMs`, `hlsSeekGapMs`) and decoder presentation are outside the harness. Direct-play seeks are the `seek/seek.range` row (Range TTFB) | none recorded | **not-yet-measured** |
| O4.3 | Scan / enrichment error rate | < 1% per run, per the [definition below](#error-rate-definition) | terminal structured log lines: `library scanned` (`issues`/`files_found`), `probe batch finished` (`failed`/`done`), `bulk enrichment finished` (`failed`/`done`; `shows_failed`/`shows_done`+`shows_failed` for show-first TV runs) | scan: 0 issues over ~6,200 files (§1, synthetic; production walk issues are not in §2) · probe: 5 of ~6,200 (§3) and 5 of ~7,000 (§2) · enrichment: ~40 failed of ~1,100 movies and 2 failed of 70+ shows on the first production run (§2) | scan + probe: **measured, inside the bar** (≈0.07 to 0.08%) · enrichment: **not-yet-measured**, the only enrichment run predates the matching fixes and the extras walk filter, so its failure counts are not values for the current code |
| O4.4 | Idle RSS | ≤ 80 MiB `mariner_process_resident_memory_bytes` (RSS, the north-star row's ~20 MB is *anon*, a smaller quantity), sampled ≥ 60 s after a scan finishes, with no playback and no requests in flight | `curl -sS -b jar http://127.0.0.1:7797/api/v1/metrics \| grep mariner_process_resident_memory_bytes` (admin session; the gauge is bytes, so 83886080) | highest recorded **live** RSS is 76 MiB mid-scan (§2); anon is ~43 MiB post-teardown (§2) | **partially measured**, the 76 MiB peak sits under the 80 MiB ceiling, but no idle reading has been recorded, so the idle cell stays `not-yet-measured` |
| O4.5 | Job queue latency under a scan burst | p99 < 5 s, admission (`POST …/download` → `202`) to first run started | start a real scan (`POST /api/v1/libraries/{id}/scan`), then burst: `node load/run.mjs jobs --config load/config.json --allow-writes --requests 20 --cleanup`. Queue latency = `started_at − created_at` per job from `GET /api/v1/admin/jobs?limit=200` (unix **seconds**, whole-second resolution). Exclude jobs with `waiting_reason = "playback_active"`: the politeness gate parks them on purpose, which is not queue contention | none recorded | **not-yet-measured** |
| O4.6 | Playback-write latency under the same scan burst | p99 < 250 ms | timed `PUT /api/v1/items/{id}/playback-state` loop (one upsert per call) while the scan and job burst are live; the per-call timings give the p99. Cross-check **for free** from `/api/v1/metrics`: scrape before and after the burst and difference `mariner_http_request_duration_seconds_bucket{method="PUT",route="/api/v1/items/:id/playback-state",le="0.25"}` against that route's `_count`, ≥ 99% in the bucket is the bar | none recorded | **not-yet-measured** |
| O4.7 | arm64 / low-power (P13) | the profile's own thresholds, on the run totals: p50 ≤ 1.5 s · p95 ≤ 6 s · p99 ≤ 12 s · error rate < 2%, at ≥ 30 requests | `cp load/config.arm64.example.json load/config.arm64.json` then `node load/run.mjs mixed --config load/config.arm64.json` ([load/README §5](../load/README.md#5-arm64--low-power-profile)) | none recorded | **not-yet-measured**, no arm64 hardware has run the harness. Those numbers are the profile's thresholds, not results; on a software-transcode Pi, HLS is a capacity signal rather than a latency target |

**Where the bars come from.** They are review bars chosen at or above what has
already been measured, never below it: 80 MiB RSS is above the documented
76 MiB live peak; 500 ms keeps one slow segment inside a player's next poll;
250 ms is an existing histogram bucket, so the playback-write bar costs no
extra tooling; 5 s is five polls of a 1 s progress poll, past which "queued"
stops being distinguishable from "stuck"; 1% of a ~7,000-item run is ~70
items, which is a pipeline bug rather than a catalog gap.

**One caveat O4.5 must survive.** Claims are ordered `priority DESC`
(`crates/db/src/models/job/repo.rs`, `claim_next`), probes run at priority 100
(`crates/core/src/services/ops/jobs/scheduler/builtins.rs`) and download
preparation uses the policy default of 0. While a full scan's probe backlog is
still queued, an admitted download therefore waits behind it, so the latency
O4.5 measures is expected to be minutes on today's priorities. The bar stays
at 5 s because it is what a user experiences; a breach means the interactive
kind needs priority over background probes, not that the bar should be
relaxed.

### Error-rate definition

Read from the `info`-level terminal events the server already logs
([`crates/api/src/events.rs`](../crates/api/src/events.rs)):

| Rate | Numerator / denominator | Log line |
|---|---|---|
| Scan (walk) | `issues` / `files_found` | `library scanned` |
| Probe | `failed` / `done` | `probe batch finished` |
| Enrichment, item libraries | `failed` / `done` | `bulk enrichment finished` |
| Enrichment, show-first TV libraries | `shows_failed` / (`shows_done` + `shows_failed`) | `bulk enrichment finished` |

`skipped` (already enriched) and `already_fresh` (probe-if-missing) are not
errors and stay out of the numerator. Extras subtrees under a show are no
longer walked at all (`tv_scan_ignores_extras_subtrees_under_a_show` in
`crates/core/src/scanner/service.rs`), so the ~250 "unparseable by design"
failures in the first production run are not part of this bar. A rate over a
handful of items is noise; the recorded runs are in the thousands.

### How to run the measurements

```sh
# once: config + target discovery
cp load/config.example.json load/config.json
$EDITOR load/config.json                     # baseUrl, credentials, thresholds
node load/run.mjs discover --config load/config.json

# O4.1 + O4.2, read-only
node load/run.mjs hls  --config load/config.json --duration 120
node load/run.mjs seek --config load/config.json --workers 8 --duration 90

# O4.5 + O4.6: real scan in flight, then the queue burst + timed writes
curl -sS -b jar -X POST http://127.0.0.1:7797/api/v1/libraries/<id>/scan
node load/run.mjs jobs --config load/config.json --allow-writes --requests 20 --cleanup
```

O4.5 from the admin API (whole-second timestamps, `waiting_reason` excluded):

```sh
curl -sS -b jar 'http://127.0.0.1:7797/api/v1/admin/jobs?limit=200' \
  | jq -r '.jobs[] | select(.started_at != null and .waiting_reason == null)
             | (.started_at - .created_at)' \
  | sort -n | awk '{a[NR]=$1} END {print "p99", a[int(0.99*NR)], "s"}'
```

O4.6 as a timed write loop against one probed item, with the scan still
running (sequential here, which is the cheapest client to reason about; run
two or three loops in parallel if you want deliberate write contention):

```sh
for i in $(seq 200); do
  curl -sS -o /dev/null -b jar -w '%{time_total}\n' \
    -X PUT http://127.0.0.1:7797/api/v1/items/<id>/playback-state \
    -H 'content-type: application/json' \
    -d '{"position_seconds":12.5,"duration_seconds":7200}' \
    >> /tmp/mariner-playback-writes.txt
done
sort -n /tmp/mariner-playback-writes.txt \
  | awk '{a[NR]=$1} END {printf "p99 %.0f ms\n", a[int(0.99*NR)]*1000}'
```

Each run writes `load/results/<run-id>.json` and `.csv` and records the
command line, config hash, seed, CPU model, cores, and memory, keep the
artifact with the reading. The `jobs` burst creates real prepared downloads on
the target instance; run it only against an instance you own
(`--cleanup` deletes what it made). Compare runs only at the same seed, same
config hash, same library contents, and comparable hardware.

### What Mariner ships / what it does not

**Ships.** Two things, no extra infrastructure: the T8 harness in
[`load/`](../load/README.md), which turns a run into a JSON/CSV artifact of
per-op latency and error numbers; and `GET /api/v1/metrics`, which is part of
the server binary (always on, admin session) and serves a Prometheus text
exposition with request counters and duration histograms keyed by method and
matched route template, process RSS/uptime/open fds, DB pool states, live HLS
sessions, and job-queue depth by status.

**Does not ship.** No alert rules, no error-budget burn rates, no recording
rules, no dashboards, no bundled Prometheus/Grafana stack, and no paging
contract. The O4 bars are gates a human applies to an artifact or a scrape;
an operator who wants alerts points their own Prometheus at
`/api/v1/metrics` and owns the rules. (Optional OTLP traces are a separate,
off-by-default compile feature, see [the observability guide](https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/observability.md).)

---

## 1. Test data: synthetic `mariner-bench`

`./mariner-bench --movies <path> --tv <path> -d./test.db` (release build,
~6,200 real files).

### Cold start (full insert)

- **Total: ~48 ms** for ~6,200 files (~127k files/sec), 0 issues, a clean
  scan. The smaller movie library runs in ~16 ms (~64k files/sec); the TV
  library in ~31 ms (~165k files/sec).

### Incremental (change detection, same DB)

- **~44 ms**, every existing file skipped, 0 inserts, 0 issues.

Change-detection overhead is negligible (runs within ~4 ms); the smaller movie
library shows lower per-library throughput, fixed overhead dominates a short
run.

---

## 2. Real data: production deployment

Fresh DB wipe; four libraries, **~7,000 items**. All figures are wall-clock
times captured from the scan/enrichment event logs; file counts are
approximate.

| Library | Items | Walk + enqueue | Probe batch | Probe failures |
|---|---|---|---|---|
| TV | ~800 | ~50 s | all probed | 0 |
| Movies | ~90 |, | all probed | 0 |
| TV Shows | ~5,100 | ~20 min | all probed | 4 |
| Movies | ~1,100 |, | all probed | 1 |

Total scan (walk + probe + enrichment enqueue): **≈ 49 min** (user dashboard:
all libraries done in 42 min). The TV-Shows walk (~20 min for ~5,100 files)
dominates, an HDD directory-tree walk under the 5-core cap.

### Enrichment completion per library

| Library | Elapsed from scan start | Result |
|---|---|---|
| TV | ~44 s | 5 shows done / 4 failed · ~200 episodes written (show-first enrichment, item counter reads 0 by design) |
| Movies | ~5 min | ~two-thirds enriched · ~30 failed |
| TV Shows | ~19 min | 70+ shows done / 2 failed · **~4,500 episodes written** · ~250 standalone extras failed (unparseable by design) |
| Movies | ~48 min | ~1,000 of ~1,100 enriched · ~40 failed |

Aggregate rates (including failures, the first real run with the new matching
algorithm, heavily polluted by the known bugs below): ~2.7 to 3.1 s/item for
movies, ~16 s/show for TV incl. the full episode tree (~4,500 episodes in
19 min).

**Failures:** on that first run, ~30 movie items hit a TVDb movie-fallback
parse abort, a handful hit a `provider_ids` OR-chain "Expression tree is too
large" error, and the rest were catalog gaps + ambiguous matches, all three
matching bugs are since fixed, and the numbers should be re-measured.

**Memory / CPU during the run:** **76 MiB mid-scan** · **~530 MiB during the
heaviest enrichment** · **~500 MiB steady post-scan** · **0.0118 cores idle**,
vs multi-GB retained on the old build. The ~500 MiB is reclaimable kernel page
cache (images + probe/enrichment reads); anon is ~43 MiB (measured
post-teardown).

**Trickplay in the scan path:** generated on-demand (serve-404), not at scan
time. Per-sprite cost: 7 to 115 s software, 11 to 52 s with HW decode (4K 10-bit
worst). Pre-generation at scan time is an open item.

---

## 3. Enrichment

### Stub mode: pipeline overhead (zero network)

`./mariner-bench --movies <path> --tv <path> -d./test.db --enrich` uses
`StubProvider` (canned data); real filenames mostly miss → `NotFound`, which
still exercises the full attempt path (parse → NFO → provider search → error).

- **~1.2 s for ~1,100 movies (~870 items/sec)**, pipeline overhead only.

### Live mode: real providers

Requires provider keys (`MARINER_PROVIDERS__TMDB__KEY` / `__TVDB__KEY`); every
item makes ≥1 HTTP call. Without credentials, items fail instantly with
`provider not configured`, the recorded run below is therefore **~100% technical
probing** (first-run probe cost + the probe-if-missing guard), not provider
throughput.

**Recorded run, ~6,200 files, live mode without credentials:**

| Run | Enrichment elapsed | Probe phase | Result |
|---|---|---|---|
| Cold (8-way probe) | ~4.4 min | ~266 s (~23 items/s) | ~6,200 probed, 5 failed |
| Incremental (same DB) | ~0.6 s | ~0.2 s | all fresh, **zero re-probes** |

Probe cost is file-size dependent, not count dependent (82 ms/item large movies vs
35 ms/item TV vs 9 to 13 ms/item small files), ffprobe header reads over the NAS are
the bottleneck, Mariner's orchestration is negligible. The probe-if-missing guard
makes daily re-runs effectively free.

### Production enrichment (real providers)

The production run (section 2) is the only real-provider measurement so far, and
its rates are distorted by the early matching bugs (now fixed). Re-measure
per-library enrichment completion after those fixes land, same table, same
method.

---

## Methodology

- **Scanner-only:** `./mariner-bench --movies <path> --tv <path> -d./results.db`;
  run 1 = cold full insert into an empty DB, run 2 = same command same DB (all
  files must skip). Dataset = extension-matched real media files, exact counts.
- **Enrichment stub:** `--enrich` with `StubProvider`, pipeline overhead, zero
  network. Technical probes run for every item regardless of metadata outcome;
  probe-if-missing skips items whose stored probe is fresh.
- **Enrichment live:** `--enrich --live` with real keys; measures provider
  throughput under the rate limiter.
- **Production real-data runs:** from the scan + enrichment event logs
  (`scan.started`, `bulk enrichment finished run_complete=true`,
  `probe.batch_progress`), docker stats / cgroup `cpu.stat` + `memory.stat` for
  memory, all under the compose resource limits in Setup.

---

## 4. Search: FTS5 spike (2026-10-09, ADR-081)

Scratch validation of SQLite FTS5 behavior before committing the search
architecture. Executed against SQLite **3.46.1** CLI; the bundled engine is
**3.46.0** with `-DSQLITE_ENABLE_FTS5` (`libsqlite3-sys 0.30.1` `build.rs:129`),
so the feature set is the same one sqlx links.

| Capability | Result |
|---|---|
| `tokenize='unicode61 remove_diacritics 2'` | ✅ token match, case-insensitive |
| Diacritic folding (`amelie` → `Amélie`) | ✅ matches |
| Prefix (`avat*` → Avatar) | ✅ |
| `bm25(fts)` ranking | ✅ returns ordered scores |
| `trigram` substring (`vata` → Avatar) | ✅ |
| `trigram` typo (`aavtra` → Avatar) | ❌ no match (no shared trigram) |
| bigram overlap (`aavtra` ∩ `avatar`) | ✅ shares `av` |
| Damerau-Levenshtein(`aavtra`,`avatar`) | `2` |

Conclusion: FTS5 `unicode61` + prefix is the ranked backbone; `trigram` is at
most a substring accelerator; typo tolerance requires the bigram-candidate +
Damerau-Levenshtein rerank fallback (ADR-081).

### Real dev dataset (2026-10-09)

Measured against a **read-only snapshot of the local dev database** after
applying the search migrations, real enriched metadata, not synthetic rows.

| Table | Rows |
|---|---|
| `media_items` | 150 |
| `media_metadata` | 120 |
| `tv_shows` | 6 |
| `people` | 872 |
| `search_index` | 998 |
| `search_vocab` (distinct terms) | 2331 |

Method: the exact item ∪ show search statement from `search_matches` (viewer
gating is a no-op for an unrestricted admin), 300 warm iterations per query,
via `sqlite3` 3.46.1 (the bundled engine is 3.46.0).

| Query | Match | Rows | p50 | p95 |
|---|---|---|---|---|
| token | `viking` | 1 | 0.65 ms | 0.70 ms |
| prefix | `viki*` | 1 | 0.62 ms | 0.71 ms |
| multi-token | `the dark*` | 3 | 0.48 ms | 0.54 ms |
| common token | `the*` | 19 | 0.41 ms | 0.46 ms |
| no match | `zzzznope*` | 0 | 0.57 ms | 0.66 ms |

Fuzzy candidate prefilter (bigrams of `aavtra`, length ±2): **153 candidates,
p50 0.97 ms, p95 1.06 ms** before the in-process Damerau-Levenshtein rerank.

`EXPLAIN QUERY PLAN` confirms the intended access paths:

- The `MATCH` is served by the FTS index, `SCAN search_index VIRTUAL TABLE
  INDEX 0:M5`, materialized per branch, never a table scan.
- All joins are index-driven (`media_items` season index, `media_metadata`
  unique index, `libraries`/`people`/cast/crew covering indexes).
- The per-provider filter probes `provider_scores` on its UNIQUE
  `(entity_type, entity_id, provider, metric)` index.
- A **direct** `ORDER BY mariner_score` uses `idx_media_metadata_mariner_score`
  / `idx_tv_shows_mariner_score`, but the browse union's compound `ORDER BY`
  still uses a temp b-tree (the `UNION ALL` materialization defeats
  index-ordered scans, the same caveat recorded for `idx_media_items_browse`).

Caveats: the dataset is small (150 items), so these are correctness/latency
sanity numbers, not a scale stress test; and this snapshot predates the score
enrichment, so `provider_scores` is empty and the per-provider filter / Mariner
sort were exercised for plan shape only, not selectivity.

### FTS sync hardening (2026-10-09)

The original sync triggers deleted by the UNINDEXED `entity_type`/`entity_id`
payload columns, which scans the whole FTS table on every source write; and the
new per-item aggregate `UPDATE` made that fire on the hot enrichment path
(measured by the efficiency sweep at **1.1 ms/item, O(N²)**). The rowid-keyed
`search_index_rows` map plus a change-guarded aggregate write fix both.

Synthetic, in-process (SQLite 3.46), 3,000 items with a metadata upsert plus the
aggregate write:

| Shape | Before | After |
|---|---|---|
| metadata upsert + aggregate write | ~1.1 ms/item (growing) | **0.051 ms/item (flat)** |
| …with the `WHEN(title/overview changed)` update guard |, | **0.021 ms/item** |

The aggregate write changes no indexed column, so guarding the FTS update trigger
(`WHEN old.title IS NOT new.title OR old.overview IS NOT new.overview`) skips the
rebuild entirely (`measured`, SQLite 3.46, 3,000 items).

`EXPLAIN QUERY PLAN` for the trigger delete is now a rowid seek,
`SCAN search_index VIRTUAL TABLE INDEX 0:=` with the map on its PK index,
instead of `SCAN search_index VIRTUAL TABLE INDEX 0:`. The rebuilt index also
drops episodes (never returned) and person rows (no reader), so the 150-item dev
snapshot indexes 25 rows (19 movies + 6 shows) instead of 998.



---

## 5. Browse pagination: keyset vs offset (2026-11-29)

Synthetic, in-process (SQLite 3.46, the 0.1.0 per-entity migrations),
**20,000 movie items** (each with a metadata row) + **2,000 TV shows**, one
movie and one TV library, `ANALYZE` run, page size 24, warm cache, 50 iterations
per shape. This measures the SQL shape only, not the hydration round-trips.

| Query | Offset (`OFFSET 4800`) | Keyset (cursor at the same row) | Speed-up |
|---|---|---|---|
| `added DESC` (recently added), library scope | **27.35 ms** | **0.05 ms** | ~550× |
| `title ASC` (effective title), library scope | **29.45 ms** | **18.39 ms** | ~1.6× |

`added` is the index-backed case: the keyset predicate seeks
`idx_media_items_browse (library_id, created_at)` (and the new
`idx_tv_shows_browse (library_id, created_at)` for the show branch), so page N
reads at most a page per branch. Effective title is `COALESCE(override,
mm.title)`, an expression no index can serve, so the keyset predicate can only
halve the scanned rows; the honest number is 1.6×, not a headline.

`EXPLAIN QUERY PLAN`, `added DESC`, page 200, before (OFFSET):

```
|--CO-ROUTINE (subquery-4)
|  `--COMPOUND QUERY
|     |--LEFT-MOST SUBQUERY
|     |  |--SEARCH l USING COVERING INDEX sqlite_autoindex_libraries_1 (id=?)
|     |  |--SCAN mi
|     |  `--CORRELATED SCALAR SUBQUERY 1/2 (presentability EXISTS)
|     `--UNION ALL
|        |--SEARCH l USING COVERING INDEX sqlite_autoindex_libraries_1 (id=?)
|        `--SCAN ts
|--SCAN (subquery-4)
`--USE TEMP B-TREE FOR ORDER BY
```

after (keyset):

```
|  |--CO-ROUTINE (subquery-3)
|  |  |--SEARCH l USING COVERING INDEX sqlite_autoindex_libraries_1 (id=?)
|  |  |--SEARCH mi USING INDEX idx_media_items_browse (library_id=? AND created_at<?)
|  |  |--CORRELATED SCALAR SUBQUERY 1/2 (presentability EXISTS)
|  |  `--USE TEMP B-TREE FOR LAST TERM OF ORDER BY
|  `--UNION ALL
|     |--CO-ROUTINE (subquery-5)
|     |  |--SEARCH l USING COVERING INDEX sqlite_autoindex_libraries_1 (id=?)
|     |  |--SEARCH ts USING INDEX idx_tv_shows_browse (library_id=? AND created_at<?)
|     |  `--USE TEMP B-TREE FOR LAST TERM OF ORDER BY
`--USE TEMP B-TREE FOR ORDER BY
```

The remaining temp b-tree is the `(result_kind, result_id)` tiebreak inside an
equal `created_at`, and the outer merge sorts at most two branch pages (≤48
rows) instead of the whole union. **Page consistency:** the cursor walk tests
(`keyset_walk_across_a_tie_boundary_is_gap_free`,
`keyset_walk_descending_rating_ties_is_gap_free`,
`keyset_walk_over_null_sort_values_is_gap_free`) reproduce the full listing
exactly, no gaps, no duplicates, across a title tie that spans the item/show
branch boundary, a DESC sort where every row shares one rating, and the
non-NULL → NULL boundary.

---

## 6. Theme boot hot path (2026-11-29, P14)

`GET /api/v1/theme/boot.js` is render-blocking, so its cost lands in front of
every cold page load. Before this change the route re-resolved the package's
`extends` chain (cloning the token map once per level) and re-serialized the
whole manifest on every request. Resolution now runs at registry-build time and
the rendered script is cached per `(resolved theme id, ProfileKind, engine
state)`; the read path is a map lookup plus an `Arc::clone`.

Measured on the HDD dev box, `--release`, in-process (real router through
`tower`'s `oneshot`, anonymous viewer, warm catalog), 2,000 `boot.js` requests
and 20,000 to 200,000 micro-iterations. Allocation counts come from a counting
global allocator in the temporary harness (removed after capture). Before = the baseline commit used for this comparison.

| Path | Before | After | Change |
|---|---|---|---|
| `ThemeRegistry::resolve` (one package) | 18.2 µs · 479 allocs | **0.013 µs · 0 allocs** | ~1,400× faster; token-map clone gone |
| Resolve + serialize + render a script (cold) | 22.5 µs · 491 allocs | **2.8 µs · 12 allocs** | ~8× faster |
| `GET /api/v1/theme/boot.js` end to end | 73.7 µs · 673 allocs | **~40 µs · 347 allocs** (39.9 to 46.9 µs across runs) | ~1.9× faster; remaining cost is middleware + one engine-state read |

The end-to-end row still includes the auth middleware, the engine kill-switch
read, and the response body copy; the render itself no longer allocates a token
map or a JSON payload per request.

**Cache bound:** the rendered-script cache holds at most
`packages × 3 personas` entries, 30 with the 10 built-ins, plus 3 per upload,
cleared by every import/activate/delete/kill-switch write. The engine state is
part of the key, but the kill switch invalidates the cache, so at most one state
is live per generation. At ~5.2 KB per script that is ~156 KB for the built-in
catalog, a hard ceiling rather than a hint. `invalidate` bumps a generation
that is part of every key, so a script rendered from a pre-mutation registry can
never be served.

---

## Analysis (as of 2026-08-30)

- **Scanning is not the bottleneck.** Synthetic cold scan 48 ms / ~6.2k files;
  production walk dominated by HDD I/O (~5,000 files ~20 min) and capped at 5
  cores, both are environment, not code.
- **Change detection is free** (44 ms synthetic; ~0.6 s re-run guard for ~6.2k).
- **Enrichment is the open question.** The first real run (~49 min total, worst
  library 48 min) is not a fair baseline, most failures trace to two code bugs
  plus catalog gaps, all fixed. Re-measure after the fixes; the per-library
  enrichment table in section 2 is the template.
- **Memory is healthy and explained:** ~43 MiB anon + reclaimable page cache; the
  "1 GB after playback" readings were remux-cache page cache + dashboard
  `rate[5m]` decay artifacts (resolved).

## Atomic show Apply (2026-12-26)

One local macOS arm64 debug run with 400 files, 5,000 provider episodes,
translated titles and 15 cast members committed in 133.03 ms. Eight high-lane
playback updates queued behind the selected replacement completed in
133.41–133.42 ms from release of the test lock. The transaction inserted
4,600 gaps in batches of at most 500. These timings exclude provider fetch
and filesystem inspection. High-priority writes cannot interrupt the transaction.

Reproduce with `cargo test -p mariner-db replacement_fences_file_drift -- --nocapture`.
The separate 25 ms lock-contention case times out at `BEGIN IMMEDIATE`,
before replacement executes. It verifies actor shutdown and preservation
of the prior target, not rollback during commit.

### Dense local inventory

On the same local debug setup, inspecting the database rows and sidecar
paths of 5,000 dotted files took 152.47 ms. Fifty exact NFO sidecars were
protected. Replacing the other 4,950 episodes with translated titles, stills,
scores and 15 cast members and reading back the gaps took 1.515 s. Eight
queued playback updates completed by 1.516 s from lock release. File
creation, fixture seeding and provider latency are excluded. A repeat with
an explicit `BEGIN IMMEDIATE` test lock measured 127.38 ms inspection,
1.393 s commit and 1.394 s through the last checkpoint. Both observations
exceed a one-second command timeout; neither is an upper bound.

With cooperative checkpoints enabled, the default-budget run measured
128.70 ms inspection, 1.499 s commit and 1.500 s through the last queued
checkpoint. The one-second regression uses a separate 400-file dense
inventory and advances virtual time to 850 ms after 200 registry inserts.
It verifies savepoint rollback, unchanged generation and a successful
subsequent playback write. This is a correctness test, not a latency sample.

Reproduce with `cargo test -p mariner-core dense_replacement_inspection -- --ignored --nocapture`.

## Playback startup and backpressure (2027-01-01)

Local observations only. Compare `7ca871d8` with the M7 changes on that base,
before rebasing onto `b1bcfb13`. Use a production Vite build, debug server on
loopback, software encoding, and an isolated Chromium session. The fixture
was a 150 s MKV with 640×360 24 fps HEVC test video and AAC sine audio.
Restart the server between cycles. Within each cycle, open a fresh document
for Play at 0 and 45 s, immediately accept Resume, and repeat each against
the same HLS session. For warm navigation, go back and play again in the
same document. Start two rooms with two connected ready seats and join two
already playing rooms per cycle.

Milliseconds from click to `playing`, median (min–max), four cycles per build:

| Start | Before | After |
|---|---:|---:|
| Solo, new | 706 (693–839) | 354 (351–356) |
| Resume, new | 711 (708–717) | 357 (356–365) |
| Solo, reused | 500 (493–522) | 155 (153–161) |
| Resume, reused | 493 (491–497) | 154 (148–214) |
| Warm navigation, reused | 185 (182–195) | 139 (137–140) |
| Party host | 411 (405–847) | 335 (315–1171) |
| Live join | 480 (444–506) | 126 (86–129) |

One reused solo capture ended at first frame (156 ms) before `playing` was
recorded, leaving three after samples for that row. Background frame callbacks
can skip frames. Restricting presentation timestamps to `presentedFrames = 1`,
fresh solo measured 349 and 351 ms after (698 ms before). Concurrent builds
overlapped the last cycle: the two slow host starts spent 1069 and 698 ms
in the start request. These measurements do not establish tail latency.

Fresh solo HLS creation began at 12 ms after Play (previously 316 ms);
creation itself took about 235 ms on both builds. First segment response
started at 341 ms (previously 687 ms). All 36 after captures fetched the
master once, down from two requests normally and up to four in party mode.
Entry JS grew from 369.93 to 370.80 kB gzip; the separate 0.30 kB route
disappeared and lazy hls.js remained 187.09 kB gzip.

With one direct slot and a 1 s injected stall duration the baseline still
returned Busy after 4.7 s despite child exit. In the [chaos run](chaos.md),
the next request acquired the slot at 981 ms and the child was observed gone
at 991 ms, measured from observing the full queue. Disconnect
and shutdown each admitted a follow-up within 1 ms; a slow reader received
all 2 MiB. CI checks lifecycle and playback behavior independently of these
machine-specific numbers.
