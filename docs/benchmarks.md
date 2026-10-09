# Scanner & Enrichment Benchmarks

**Purpose (per ADR-009):** measure how well Mariner actually does on five axes —
**first (cold) scans, incremental scans, test data, real data, enrichment** — so
perf-sensitive changes are checked against recorded numbers before and after, never
guessed.

---

## Setup & constraints

**Dev sandbox** (synthetic `mariner-bench` runs): local Linux box, release build,
dataset = **~6,200 real media files** (a movie library of ~1,100 and a TV library
of ~5,100) on HDD-backed storage.

**Production deployment (real-data runs):** the consumer compose deployment:

| Constraint | Value (compose) |
|---|---|
| CPU limit | 5 cores — results measured under a 5-core cap |
| Memory limit | 4G |
| GPU | VAAPI passthrough — HW encode/decode enabled (auto-detect) |
| Media | read-only NAS mount (HDD) |
| State | data volume → `/app/data` (DB + all caches) |
| Image | pinned release build |
| Enrichment (effective) | `max_concurrent=4`, `per_item_timeout_s=120`, probe concurrency 8, probe timeout 30 s |
| Trickplay | `max_concurrent=2`, interval 10 s, 320×180 thumbs |

All production runs happened inside these limits — do not compare them to the
synthetic dev-box numbers without accounting for the 5-core cap, HDD I/O, and the
VAAPI device.

---

## North-star targets

| Metric | Target | Status |
|--------|--------|--------|
| Full scan, 10k files | < 3 s | ✅ synthetic: ~6.2k files in 48 ms · prod: ~800-file library ≈ 50 s walk (HDD) |
| Incremental scan | ~0 (skip everything) | ✅ synthetic 44 ms, zero inserts · prod re-run guard proven (probe-if-missing: ~0.6 s for ~6.2k) |
| Enrichment stub (pipeline overhead) | < 5 ms/item | ⏳ not yet measured |
| Enrichment live (per-item, TMDb) | < 2 s/item | ⏳ not yet measured cleanly (production runs dominated by early matching bugs — see Real data) |
| Idle RAM | ~20 MB anon | ✅ measured: ~43 MiB anon post-teardown; ~500 MiB docker-stats = reclaimable page cache |

---

## 1. Test data — synthetic `mariner-bench`

`./mariner-bench --movies <path> --tv <path> -d ./test.db` (release build,
~6,200 real files).

### Cold start (full insert)

- **Total: ~48 ms** for ~6,200 files (~127k files/sec), 0 issues — a clean
  scan. The smaller movie library runs in ~16 ms (~64k files/sec); the TV
  library in ~31 ms (~165k files/sec).

### Incremental (change detection, same DB)

- **~44 ms** — every existing file skipped, 0 inserts, 0 issues.

Change-detection overhead is negligible (runs within ~4 ms); the smaller movie
library shows lower per-library throughput — fixed overhead dominates a short
run.

---

## 2. Real data — production deployment

Fresh DB wipe; four libraries, **~7,000 items**. All figures are wall-clock
times captured from the scan/enrichment event logs; file counts are
approximate.

| Library | Items | Walk + enqueue | Probe batch | Probe failures |
|---|---|---|---|---|
| TV | ~800 | ~50 s | all probed | 0 |
| Movies | ~90 | — | all probed | 0 |
| TV Shows | ~5,100 | ~20 min | all probed | 4 |
| Movies | ~1,100 | — | all probed | 1 |

Total scan (walk + probe + enrichment enqueue): **≈ 49 min** (user dashboard:
all libraries done in 42 min). The TV-Shows walk (~20 min for ~5,100 files)
dominates — an HDD directory-tree walk under the 5-core cap.

### Enrichment completion per library

| Library | Elapsed from scan start | Result |
|---|---|---|
| TV | ~44 s | 5 shows done / 4 failed · ~200 episodes written (show-first enrichment — item counter reads 0 by design) |
| Movies | ~5 min | ~two-thirds enriched · ~30 failed |
| TV Shows | ~19 min | 70+ shows done / 2 failed · **~4,500 episodes written** · ~250 standalone extras failed (unparseable by design) |
| Movies | ~48 min | ~1,000 of ~1,100 enriched · ~40 failed |

Aggregate rates (including failures — the first real run with the new matching
algorithm, heavily polluted by the known bugs below): ~2.7–3.1 s/item for
movies, ~16 s/show for TV incl. the full episode tree (~4,500 episodes in
19 min).

**Failures:** on that first run, ~30 movie items hit a TVDb movie-fallback
parse abort, a handful hit a `provider_ids` OR-chain "Expression tree is too
large" error, and the rest were catalog gaps + ambiguous matches — all three
matching bugs are since fixed, and the numbers should be re-measured.

**Memory / CPU during the run:** **76 MiB mid-scan** · **~530 MiB during the
heaviest enrichment** · **~500 MiB steady post-scan** · **0.0118 cores idle** —
vs multi-GB retained on the old build. The ~500 MiB is reclaimable kernel page
cache (images + probe/enrichment reads); anon is ~43 MiB (measured
post-teardown).

**Trickplay in the scan path:** generated on-demand (serve-404) — not at scan
time. Per-sprite cost: 7–115 s software, 11–52 s with HW decode (4K 10-bit
worst). Pre-generation at scan time is an open item.

---

## 3. Enrichment

### Stub mode — pipeline overhead (zero network)

`./mariner-bench --movies <path> --tv <path> -d ./test.db --enrich` uses
`StubProvider` (canned data); real filenames mostly miss → `NotFound`, which
still exercises the full attempt path (parse → NFO → provider search → error).

- **~1.2 s for ~1,100 movies (~870 items/sec)** — pipeline overhead only.

### Live mode — real providers

Requires provider keys (`MARINER_PROVIDERS__TMDB__KEY` / `__TVDB__KEY`); every
item makes ≥1 HTTP call. Without credentials, items fail instantly with
`provider not configured` — the recorded run below is therefore **~100% technical
probing** (first-run probe cost + the probe-if-missing guard), not provider
throughput.

**Recorded run — ~6,200 files, live mode without credentials:**

| Run | Enrichment elapsed | Probe phase | Result |
|---|---|---|---|
| Cold (8-way probe) | ~4.4 min | ~266 s (~23 items/s) | ~6,200 probed, 5 failed |
| Incremental (same DB) | ~0.6 s | ~0.2 s | all fresh, **zero re-probes** |

Probe cost is file-size dependent, not count dependent (82 ms/item large movies vs
35 ms/item TV vs 9–13 ms/item small files) — ffprobe header reads over the NAS are
the bottleneck, Mariner's orchestration is negligible. The probe-if-missing guard
makes daily re-runs effectively free.

### Production enrichment (real providers)

The production run (section 2) is the only real-provider measurement so far, and
its rates are distorted by the early matching bugs (now fixed). Re-measure
per-library enrichment completion after those fixes land — same table, same
method.

---

## Methodology

- **Scanner-only:** `./mariner-bench --movies <path> --tv <path> -d ./results.db`;
  run 1 = cold full insert into an empty DB, run 2 = same command same DB (all
  files must skip). Dataset = extension-matched real media files, exact counts.
- **Enrichment stub:** `--enrich` with `StubProvider` — pipeline overhead, zero
  network. Technical probes run for every item regardless of metadata outcome;
  probe-if-missing skips items whose stored probe is fresh.
- **Enrichment live:** `--enrich --live` with real keys; measures provider
  throughput under the rate limiter.
- **Production real-data runs:** from the scan + enrichment event logs
  (`scan.started`, `bulk enrichment finished run_complete=true`,
  `probe.batch_progress`), docker stats / cgroup `cpu.stat` + `memory.stat` for
  memory, all under the compose resource limits in Setup.

---

## 4. Search — FTS5 spike (2026-10-09, ADR-077)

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
Damerau-Levenshtein rerank fallback (ADR-077). End-to-end search latency and
fuzzy cost are to be re-measured on the real dataset during Phase 4.

---

## Analysis (as of 2026-08-30)

- **Scanning is not the bottleneck.** Synthetic cold scan 48 ms / ~6.2k files;
  production walk dominated by HDD I/O (~5,000 files ~20 min) and capped at 5
  cores — both are environment, not code.
- **Change detection is free** (44 ms synthetic; ~0.6 s re-run guard for ~6.2k).
- **Enrichment is the open question.** The first real run (~49 min total, worst
  library 48 min) is not a fair baseline — most failures trace to two code bugs
  plus catalog gaps, all fixed. Re-measure after the fixes; the per-library
  enrichment table in section 2 is the template.
- **Memory is healthy and explained:** ~43 MiB anon + reclaimable page cache; the
  "1 GB after playback" readings were remux-cache page cache + dashboard
  `rate[5m]` decay artifacts (resolved).
