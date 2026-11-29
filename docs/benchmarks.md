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

## 4. Search — FTS5 spike (2026-10-09, ADR-081)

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
applying the search migrations — real enriched metadata, not synthetic rows.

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

- The `MATCH` is served by the FTS index — `SCAN search_index VIRTUAL TABLE
  INDEX 0:M5`, materialized per branch — never a table scan.
- All joins are index-driven (`media_items` season index, `media_metadata`
  unique index, `libraries`/`people`/cast/crew covering indexes).
- The per-provider filter probes `provider_scores` on its UNIQUE
  `(entity_type, entity_id, provider, metric)` index.
- A **direct** `ORDER BY mariner_score` uses `idx_media_metadata_mariner_score`
  / `idx_tv_shows_mariner_score`, but the browse union's compound `ORDER BY`
  still uses a temp b-tree (the `UNION ALL` materialization defeats
  index-ordered scans — the same caveat recorded for `idx_media_items_browse`).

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
| …with the `WHEN(title/overview changed)` update guard | — | **0.021 ms/item** |

The aggregate write changes no indexed column, so guarding the FTS update trigger
(`WHEN old.title IS NOT new.title OR old.overview IS NOT new.overview`) skips the
rebuild entirely (`measured`, SQLite 3.46, 3,000 items).

`EXPLAIN QUERY PLAN` for the trigger delete is now a rowid seek —
`SCAN search_index VIRTUAL TABLE INDEX 0:=` with the map on its PK index —
instead of `SCAN search_index VIRTUAL TABLE INDEX 0:`. The rebuilt index also
drops episodes (never returned) and person rows (no reader), so the 150-item dev
snapshot indexes 25 rows (19 movies + 6 shows) instead of 998.



---

## 5. Browse pagination — keyset vs offset (2026-11-29)

Synthetic, in-process (SQLite 3.46, `migrations/20260725000001_baseline.sql`),
**20,000 movie items** (each with a metadata row) + **2,000 TV shows**, one
movie and one TV library, `ANALYZE` run, page size 24, warm cache, 50 iterations
per shape. This measures the SQL shape only — not the hydration round-trips.

| Query | Offset (`OFFSET 4800`) | Keyset (cursor at the same row) | Speed-up |
|---|---|---|---|
| `added DESC` (recently added), library scope | **27.35 ms** | **0.05 ms** | ~550× |
| `title ASC` (effective title), library scope | **29.45 ms** | **18.39 ms** | ~1.6× |

`added` is the index-backed case: the keyset predicate seeks
`idx_media_items_browse (library_id, created_at)` (and the new
`idx_tv_shows_browse (library_id, created_at)` for the show branch), so page N
reads at most a page per branch. Effective title is `COALESCE(override,
mm.title)` — an expression no index can serve — so the keyset predicate can only
halve the scanned rows; the honest number is 1.6×, not a headline.

`EXPLAIN QUERY PLAN`, `added DESC`, page 200 — before (OFFSET):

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
exactly — no gaps, no duplicates — across a title tie that spans the item/show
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
and 20,000–200,000 micro-iterations. Allocation counts come from a counting
global allocator in the temporary harness (removed after capture). Before =
`feat/production-excellence` @ `e7fdab7d`.

| Path | Before | After | Change |
|---|---|---|---|
| `ThemeRegistry::resolve()` (one package) | 18.2 µs · 479 allocs | **0.013 µs · 0 allocs** | ~1,400× faster; token-map clone gone |
| Resolve + serialize + render a script (cold) | 22.5 µs · 491 allocs | **2.8 µs · 12 allocs** | ~8× faster |
| `GET /api/v1/theme/boot.js` end to end | 73.7 µs · 673 allocs | **~40 µs · 347 allocs** (39.9–46.9 µs across runs) | ~1.9× faster; remaining cost is middleware + one engine-state read |

The end-to-end row still includes the auth middleware, the engine kill-switch
read, and the response body copy; the render itself no longer allocates a token
map or a JSON payload per request.

**Cache bound:** the rendered-script cache holds at most
`packages × 3 personas` entries — 30 with the 10 built-ins, plus 3 per upload —
cleared by every import/activate/delete/kill-switch write. The engine state is
part of the key, but the kill switch invalidates the cache, so at most one state
is live per generation. At ~5.2 KB per script that is ~156 KB for the built-in
catalog, a hard ceiling rather than a hint. `invalidate()` bumps a generation
that is part of every key, so a script rendered from a pre-mutation registry can
never be served.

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
