# Scanner Benchmarks

**Last updated:** 2026-07-28

> Per ADR-009, every scanning / perf-sensitive task must be checked against
> the north-star numbers (sub-3s scan of 10k files, ~20MB idle RAM) before
> being marked done.
>
The benchmark harness exists at `crates/mariner-bench`, built via
`bash scripts/build-bench.sh`. Results go here.

## Scope

These benchmarks measure **only the filesystem scanner** — directory walking,
extension filtering, size/mtime comparison, and SQLite upserts. No metadata
provider calls, no HTTP fetches, no NFO parsing. The benchmark validates two
things:

1. **Cold start** — first scan of a directory tree: every matching file is new.
2. **Incremental (change detection)** — second scan against the same database:
   every file should be skipped (MAR-005), proving no unnecessary DB writes.

RAM measurements are not yet recorded — deferred to MAR-039 (benchmark suite task).
The bench binary exists and is functional; measuring idle RSS requires running
separately from the scanner bench and sampling `/proc/self/status`.

## North-star targets

| Metric | Target | Status |
|--------|--------|--------|
| Full scan, 10k files | < 3 s | ✅ 6 193 files in 48 ms|
| Idle RAM usage | ~20 MB | ⏳ Not yet measured |

## Environment

- **Machine:** Local NAS (hostname: `mariner-hq`)
- **Storage:** HDD-backed share mounted at `/mnt/nas_disk1/media/`
- **OS:** Linux (exact distro not recorded)
- **Bench binary:** statically linked release build from `cargo build --release --bin mariner-bench`
- **Dataset:**
  - `Movies/` — 1066 media files across a flat directory tree
  - `TV Shows/` — 5127 media files across a multi-series directory tree
  - Total: 6 193 files
  - Media types: `.mp4`, `.mkv`, `.avi`, `.mov` (extension-filtered per library type)

## Recorded runs

### Run 1 — Cold start (full insert)

```
$ ./mariner-bench --movies ./Movies/ --tv ./TV\ Shows/ -d ./test.db

  ╔══════════════════════════════════════════════════════════════╗
  ║              MARINER SCANNER — REAL-WORLD BENCH              ║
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
  Issues:            0 — clean scan

  ── Scanning: TV Shows ────────────────────────────────────────
  Duration:                    31 ms
  Throughput:                 165014 files/sec
  Files found:                  5127
  Files inserted:               5127
  Files skipped:                   0
  Issues:            0 — clean scan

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

### Run 2 — Incremental (change detection)

Same command, same database. All files unchanged — proves MAR-005 skips
every already-known file.

```
$ ./mariner-bench --movies ./Movies/ --tv ./TV\ Shows/ -d ./test.db

  ── Scanning: Movies ──────────────────────────────────────────
  Duration:                    16 ms
  Throughput:                  65983 files/sec
  Files found:                  1066
  Files inserted:                  0
  Files skipped:                1066
  Issues:            0 — clean scan

  ── Scanning: TV Shows ────────────────────────────────────────
  Duration:                    27 ms
  Throughput:                 185298 files/sec
  Files found:                  5127
  Files inserted:                  0
  Files skipped:                5127
  Issues:            0 — clean scan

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

Change-detection overhead is negligible — runs 1 and 2 are within ~4 ms of
each other. Every existing file was correctly skipped, and no false-positive
inserts occurred.

## Analysis

- **Cold start:** 6 193 files indexed in 48 ms (127k files/sec). This is well
  under the north-star target of 3 s for 10k files.
- **Incremental:** 6 193 files validated in 44 ms. MAR-005 change detection
  works correctly: zero inserts, zero updates, zero false missing-marks.
- **Per-library throughput:** The smaller movie library (1066 files) saw lower
  throughput (63k vs 165k files/sec) due to fixed overhead (DB init, path
  validation) dominating a short run.
- **Idle RAM:** Not yet measured — requires running separately from the bench
  binary and sampling RSS.

## Methodology

- **Command:** `./mariner-bench --movies /path/to/Movies --tv /path/to/TV_Shows -d ./results.db`
- **First run (cold):** full insert of all files into an empty database.
- **Second run (incremental):** same command, same DB — all files should be skipped.
- **Dataset:** Real media library on HDD-backed storage. File counts are exact
  counts of extension-matched media files in each directory tree.

See `README.md` for build and deploy instructions.
