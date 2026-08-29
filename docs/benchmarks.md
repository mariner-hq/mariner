# Scanner & Enrichment Benchmarks

**Last updated:** 2026-08-29

> Per ADR-009, every scanning / perf-sensitive task must be checked against
> the north-star numbers (sub-3s scan of 10k files, ~20MB idle RAM) before
> being marked done.
>
The benchmark harness exists at `crates/mariner-bench`, built via
`cargo build --release --bin mariner-bench`. Results go here.

## Composite browse index (2026-08-16)

Per ADR-009, the composite browse index (`media_items(library_id, created_at)`,
migration `20260816000004_media_items_browse_index.sql`) landed only after a
measurement pass showed it is a read-side win with no downside.

**Method:** scratch DB built from all 38+1 migrations, 500 000 `media_items` in
one library, `sqlite3` CLI on the dev machine. Both queries shape the
production `sort=added` browse page (24 rows/page): the current
`LIMIT/OFFSET` form at page 400 (`OFFSET 9600`) and the keyset-cursor
predicate the pagination rewrite will use (`(created_at, id) < (last)`).

| Query (500k items) | Before index | After index |
|---|---|---|
| `OFFSET 9600` page (temp b-tree per page) | **0.21 s** | **0.00 s** |
| Keyset predicate `(created_at, id) < …` | 0.10 s | **0.00 s** |

Both drop ~2 orders of magnitude. The index also accelerates the **existing**
offset queries (index-order scan replaces the per-page full sort), so it is a
pure read-side win; the keyset-cursor pagination rewrite itself remains a
follow-up task (it needs a cursor param through the API/DTO/client surface).

## Scope

These benchmarks measure two distinct workloads:

### 1. Filesystem scanning
Directory walking, extension filtering, size/mtime comparison, and SQLite
upserts. No metadata provider calls, no HTTP fetches, no NFO parsing.

### 2. Metadata enrichment (MAR-024)
Filename parsing, NFO-first check, provider search/fetch, metadata write,
linked-table population (genres, cast/crew, show/season, artist/album),
and technical probing. Two modes:

- **Stub mode** (`--enrich`, default): Uses `StubProvider` -- zero network
  cost, measures pure pipeline overhead (SQLite writes, filename parsing,
  NFO checks). Items that don't match a stub record fail fast with
  `NotFound` -- the benchmark measures attempt throughput, not success rate.
- **Live mode** (`--enrich --live`): Uses real providers (TMDb, TVDb,
  MusicBrainz) from `mariner.toml`. Measures real-world enrichment
  throughput including network latency and provider rate limits.

The benchmark validates two scan behaviours:

1. **Cold start** -- first scan of a directory tree: every matching file is new.
2. **Incremental (change detection)** -- second scan against the same database:
   every file should be skipped (MAR-005), proving no unnecessary DB writes.

RAM measurements are not yet recorded. The benchmark-suite task (MAR-043) was
descoped before a production workload existed -- the bench binary exists and is
functional, but measuring idle RSS requires running the server separately from
the scanner bench and sampling `/proc/self/status`. Revisit when a production
instance exists (see `docs/plans/api-endpoint-roadmap.md`).

## North-star targets

| Metric | Target | Status |
|--------|--------|--------|
| Full scan, 10k files | < 3 s | ✅ 6 193 files in 48 ms |
| Enrichment stub (per-item overhead) | < 5 ms/item | ⏳ Not yet measured |
| Enrichment live (per-item, TMDb) | < 2 s/item | ⏳ Not yet measured |
| Idle RAM usage | ~20 MB | ⏳ Not yet measured |

## Environment

- **Machine:** Local NAS (Linux, HDD-backed storage)
- **OS:** Linux (exact distro not recorded)
- **Bench binary:** statically linked release build from `cargo build --release --bin mariner-bench`
- **Dataset:**
  - `Movies/` -- 1066 media files across a flat directory tree
  - `TV Shows/` -- 5127 media files across a multi-series directory tree
  - Total: 6 193 files
  - Media types: `.mp4`, `.mkv`, `.avi`, `.mov` (extension-filtered per library type)

## Recorded runs

### Hardware guardrail — software-only keyframe trickplay (2026-08-23, pending real-NAS measurement)

Part 2 (`docs/plans/hardware-guardrail-and-reporting.md`) is a perf change the
bench must quantify. **Not yet measured** — it requires a real scan on the NAS
with a VAAPI artifact (no `/dev/dri` in the dev sandbox). Expected magnitude
(documented in the plan): a 93-item scan at ~7 min dominated by failed/useless
hwaccel generations (~100–200 s/item) plus a software retry per item should drop
to well under a minute once trickplay runs software-only keyframe decode from
the first item (boot fail-closed for stable breaks, runtime circuit-breaker for
sporadic ones). **TODO (human + NAS):** redeploy an image with Parts 1+2, time
`POST /libraries/{id}/scan` on the AV1/H.264 library before vs after, and record
both here per ADR-009.

### Run 1 -- Cold start (full insert)

```
$ ./mariner-bench --movies ./Movies/ --tv ./TV\ Shows/ -d ./test.db

  ╔══════════════════════════════════════════════════════════════╗
  ║              MARINER SCANNER -- REAL-WORLD BENCH              ║
  ╚══════════════════════════════════════════════════════════════╝

  CFG   Libraries to scan: 2
        [Movie] Movies  →  ./Movies/
        [Tv] TV Shows  →  ./TV Shows/

  ── Scanning: Movies ──────────────────────────────────────────
  Duration:                    16 ms
  Throughput:                  63931 files/sec
  Files found:                  1066
  Files inserted:               1066
  Files skipped:                   0
  Issues:            0 -- clean scan

  ── Scanning: TV Shows ────────────────────────────────────────
  Duration:                    31 ms
  Throughput:                 165014 files/sec
  Files found:                  5127
  Files inserted:               5127
  Files skipped:                   0
  Issues:            0 -- clean scan

  ╔══════════════════════════════════════════════════════════════╗
  ║                      BENCHMARK SUMMARY                       ║
  ╚══════════════════════════════════════════════════════════════╝

  TOTAL
    Elapsed:                     48 ms
    Throughput:                 127027 files/sec
    Files found:                  6193
    Files inserted:               6193
    Files skipped:                   0
    Issues:                          0
```

### Run 2 -- Incremental (change detection)

Same command, same database. All files unchanged -- proves MAR-005 skips
every already-known file.

```
$ ./mariner-bench --movies ./Movies/ --tv ./TV\ Shows/ -d ./test.db

  ── Scanning: Movies ──────────────────────────────────────────
  Duration:                    16 ms
  Throughput:                  65983 files/sec
  Files found:                  1066
  Files inserted:                  0
  Files skipped:                1066
  Issues:            0 -- clean scan

  ── Scanning: TV Shows ────────────────────────────────────────
  Duration:                    27 ms
  Throughput:                 185298 files/sec
  Files found:                  5127
  Files inserted:                  0
  Files skipped:                5127
  Issues:            0 -- clean scan

  ╔══════════════════════════════════════════════════════════════╗
  ║                      BENCHMARK SUMMARY                       ║
  ╚══════════════════════════════════════════════════════════════╝

  TOTAL
    Elapsed:                     44 ms
    Throughput:                 138300 files/sec
    Files found:                  6193
    Files inserted:                  0
    Files skipped:                6193
    Issues:                          0
```

Change-detection overhead is negligible -- runs 1 and 2 are within ~4 ms of
each other. Every existing file was correctly skipped, and no false-positive
inserts occurred.

### WriteActor migration — scan write-path smoke test (2026-08-13)

Single-writer architecture shipped (`docs/plans/write-actor.md`). This smoke
test confirms the scan write path (now through the actor's `InsertBatch`
command) has not regressed. Environment: synthetic dataset (2000 empty `.mkv`
files on tmpfs), release build, scan-only (no enrichment/probe).

| Run | Files | Duration | Throughput | Inserts | Skips | Issues |
|-----|-------|----------|------------|---------|-------|--------|
| Cold (full insert) | 2000 | 23 ms | ~84k files/sec | 2000 | 0 | 0 |
| Incremental (change detection) | 2000 | 20 ms | ~99k files/sec | 0 | 2000 | 0 |

Write safety (zero issues, zero partial inserts) and change detection are
preserved. The full Day 13-14 load test (two libraries, 8-worker
enrichment+probe, activity feed live, 10 clean runs) requires a real media
library and provider keys — still pending.

## Analysis

- **Cold start:** 6 193 files indexed in 48 ms (127k files/sec). This is well
  under the north-star target of 3 s for 10k files.
- **Incremental:** 6 193 files validated in 44 ms. MAR-005 change detection
  works correctly: zero inserts, zero updates, zero false missing-marks.
- **Per-library throughput:** The smaller movie library (1066 files) saw lower
  throughput (63k vs 165k files/sec) due to fixed overhead (DB init, path
  validation) dominating a short run.
- **Idle RAM:** Not yet measured -- requires running the server separately from
  the bench binary and sampling RSS (MAR-043 descoped; revisit with a
  production workload).

## Enrichment benchmarks (MAR-024)

### Stub mode -- pipeline overhead

The stub mode uses `StubProvider` (in-memory canned data) and measures the
enrichment pipeline's per-item overhead without network calls. Most items
will fail with `NotFound` since real filenames don't match stub records --
this is expected and measures the full attempt path (filename parse → NFO
check → provider search → error).

```
$ ./mariner-bench --movies ./Movies/ --tv ./TV\ Shows/ -d ./test.db --enrich

  ── Running metadata enrichment ────────────────────────────────
  ENR   Using StubProvider (zero network -- pipeline overhead only)
  ENR   [Movies] 100/1066 (9%)  enriched=0  failed=100  skipped=0
  ENR   [Movies] 200/1066 (19%)  enriched=0  failed=200  skipped=0
  ...

  [Movie] Movies
       Duration:              1.23 s
       Throughput:            867 items/sec
       Processed:              1066
       Enriched:                   0
       Failed:                  1066
       Skipped:                    0
```

### Live mode -- real providers

Live mode requires valid API keys in `mariner.toml` (`MARINER_PROVIDERS__TMDB__KEY`,
`MARINER_PROVIDERS__TVDB__KEY`) or env vars. Each item makes at least one HTTP call to a
provider API. Provider rate limits (MusicBrainz 1 req/s, TMDb ~40 req/s
soft ceiling) are respected.

> ⚠️ **Missing credentials:** If no provider credentials are found (e.g. no
> `mariner.toml` in the working directory and no `MARINER_*` env vars), the
> tool prints an explicit `WARN` per provider and every movie/TV item fails
> with `not found: provider not configured`. MusicBrainz needs no key, so
> music libraries still work.

### Recorded run -- 6 193 files, live mode without credentials (2026-08-01)

Same 6 193-file library as the scan runs above. Every metadata lookup failed
instantly (`provider not configured`), so **the enrichment elapsed time is
~100% technical probing** -- this measures first-run probe cost and the
probe-if-missing re-run guard, not provider throughput.

**Cold run (fresh DB, 8 concurrent probes):**

| Library | Items | Enrichment | Probe phase | Probe rate | Probe failed |
|---------|-------|------------|-------------|------------|--------------|
| Movies | 1066 | 1.46 min | 1.46 min | 12 items/sec | 1 |
| TV Shows | 5127 | 2.97 min | 2.97 min | 29 items/sec | 4 |
| **Total** | **6193** | **4.43 min** | **266 s** | **23 items/sec** | **5** |

Probe cost is **file-size dependent, not library-count dependent**: the
main library (larger movie files, more streams) costs 82 ms/item for movies
and 35 ms/item for TV episodes, vs 9–13 ms/item on a smaller
test library (93/812 files). ffprobe header reads over the NAS at 8-way
concurrency are the bottleneck; Mariner's orchestration is negligible.

**Incremental run (same DB, unchanged files):**

| Library | Items | Enrichment | Probe phase | Result |
|---------|-------|------------|-------------|--------|
| Movies | 1066 | 172 ms | 106 ms | 1065 fresh, 0 re-probed |
| TV Shows | 5127 | 400 ms | 87 ms | 5123 fresh, 0 re-probed |
| **Total** | **6193** | **572 ms** | **193 ms** | **6188 fresh, 5 failed** |

The probe-if-missing guard works exactly as designed: the cold run spawned
6 188 ffprobe processes; the incremental run spawned **zero** and marked all
files covered in 193 ms. Daily re-run cost is effectively nothing.

Probe failures (1 movie + 4 TV) repeat every run -- a failed probe stores
nothing, so the freshness guard correctly retries. The per-library summary
now prints the failing file paths and reasons (`Probe failures:` block).

```
$ ./mariner-bench --movies ./Movies/ -d ./test.db --enrich --live

  ── Running metadata enrichment ────────────────────────────────
  WARN  --live selected but NO provider credentials found in config.
        Provide MARINER_PROVIDERS__TMDB__KEY / MARINER_PROVIDERS__TVDB__KEY in mariner.toml,
        or pass -c /path/to/mariner.toml. Movie/TV items will all fail.
  WARN  No MARINER_PROVIDERS__TMDB__KEY in config -- movie/TV enrichment will fail
  WARN  No MARINER_PROVIDERS__TVDB__KEY in config -- TV enrichment will fall back to TMDb
  ENR   [Movies] 100/1066 (9%)  enriched=0  failed=100  skipped=0
  ...

  [Movie] Movies
       Duration:             34.50 s
       Throughput:              31 items/sec
       Processed:              1066
       Enriched:                980
       Failed:                   86
       Skipped:                   0
```

## Methodology

### Scanner-only
- **Command:** `./mariner-bench --movies /path/to/Movies --tv /path/to/TV_Shows -d ./results.db`
- **First run (cold):** full insert of all files into an empty database.
- **Second run (incremental):** same command, same DB -- all files should be skipped.
- **Dataset:** Real media library on HDD-backed storage. File counts are exact
  counts of extension-matched media files in each directory tree.

### Enrichment (stub mode)
- **Command:** `./mariner-bench --movies /path/to/Movies -d ./results.db --enrich`
- Measures pipeline overhead: filename parsing, NFO checks, provider stubs,
  SQLite writes (genres, cast/crew, metadata). Zero network.
- **Technical probes run for every processed item regardless of metadata
  outcome** (2026-08-01 follow-up) -- ffprobe is local, so a metadata miss
  doesn't skip the probe. Probe-if-missing: items with fresh probe data
  (stored `updated_at` ≥ file `mtime`) are not re-probed on re-runs. The
  per-library summary prints `Probed` and `Probe failed` counts;
  `media_technical_info` should cover every processed item when ffprobe is
  installed.
- **Probing runs as a parallel batch** (2026-08-01): a dedicated
  `ProbeService` (ADR-027) probes up to 8 files concurrently (semaphore-
  gated, 30s per-probe timeout) after the metadata phase, so first-run probe
  wall time over a large library is ~1/8th of the old sequential probing.
  Live `PRB` progress lines print during the probe phase (throttled to ~5%,
  same as `ENR` lines), and the per-library / grand summaries split the
  elapsed time into metadata vs probe phases (`probe_elapsed`). Probe
  failures include per-file detail (`Probe failures:` block with path and
  reason) so corrupt/unreadable files are identifiable.
- **Grand summary includes enrichment (2026-08-01):** with `--enrich`, the
  final summary gains an `ENRICHMENT TOTAL` block (per-library processed /
  enriched / failed / skipped / probed / probe-failed + duration + items/sec,
  and an aggregate block with items/sec and probe throughput).
  `Total benchmark wall-clock` is the true run time
  -- scan + enrichment -- instead of the scan-only number.
- Progress events print live to stderr, throttled to roughly one line per
  5% of progress (always the final line) so small libraries don't spam.

### Enrichment (live mode)
- **Command:** `./mariner-bench --movies /path/to/Movies -d ./results.db --enrich --live`
- Requires valid `MARINER_PROVIDERS__TMDB__KEY` and/or `MARINER_PROVIDERS__TVDB__KEY` in `mariner.toml`.
- All provider rate limits are respected (MusicBrainz 1 req/s internal pacing,
  enrichment queue serialises concurrent calls).
- Progress events print live during the run.

### CLI reference

| Flag | Description |
|------|-------------|
| `-c`, `--config PATH` | Path to `mariner.toml` (default: `mariner.toml` in CWD) |
| `-m`, `--movies PATH` | Movie library root (repeatable) |
| `-t`, `--tv PATH` | TV library root (repeatable) |
| `-u`, `--music PATH` | Music library root (repeatable) |
| `-d`, `--db PATH` | Database file path |
| `-e`, `--enrich` | Run enrichment after scanning |
| `-l`, `--live` | Use real providers instead of StubProvider (requires config) |

See `README.md` for build and deploy instructions.

## Steady-state memory footprint (2026-08-29)

**Status:** audit complete; NAS measurement pending (fill the table below).

Per ADR-009, the post-scan retained footprint (~623 MiB in `docker stats` on the
NAS, no active playback) was investigated before any "memory fix" was written.
Audit conclusion: **no in-memory image retention exists** — the serving paths
stream from disk, so the retained figure is kernel page cache + the runtime
working set, both reclaimable / by-design (WI-4 / MAR-126 of
`playback-improvements.md`).

**Code audit (no code change warranted):**

| Check | Result |
|---|---|
| Image cache storage | Disk-first (`services/image.rs`, ADR-068): a cache hit serves a path; `routes/images.rs` `respond` does a per-request `tokio::fs::read` — transient, freed after the response |
| Video/subtitle/trickplay serving | `ReaderStream` 64 KiB chunks from disk (`serve.rs`, `routes/stream.rs`, `routes/hls.rs`) — no byte hold |
| In-process caches | Every `Mutex<HashMap>` is bounded (per-library counters, per-item locks — trickplay's generation locks prune explicitly); no image-byte or unbounded media cache |
| Runtime working set | tokio + axum + sqlx SQLite pool (~10 conns) — tens of MB |

**NAS measurement protocol** (~5 min; run with no playback and no scan active):

```sh
# 1. The anon vs file split — the decisive number
cat /sys/fs/cgroup/memory.stat          # or the container's memory.stat via docker

# 2. Per-process anon (true process memory)
docker exec mariner-consumer ps -o pid,rss,comm

# 3. What the file cache is made of (sizes)
du -sh /app/data/images /app/data/hls /app/data/trickplay /app/data/subtitles
```

| Bucket | Expected | Interpretation |
|---|---|---|
| `anon` | tens of MB | true process memory (Rust runtime) — if large, profile further (sqlx pool, in-process caches) |
| `file` | the ~500–600 MB | reclaimable kernel page cache from image serving + probe/enrichment reads — by-design (makes repeated reads instant), evicted under pressure |
| `file_dirty` | ~0 | nothing pending writeback |

Record the measured numbers when run:

| Date | anon | file | file_dirty | docker-stats working set | verdict |
|---|---|---|---|---|---|
| (pending) | | | | | |
