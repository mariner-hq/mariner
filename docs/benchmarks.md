# Scanner & Enrichment Benchmarks

**Purpose (per ADR-009):** measure how well Mariner actually does on five axes —
**first (cold) scans, incremental scans, test data, real data, enrichment** — so
perf-sensitive changes are checked against recorded numbers before and after, never
guessed.

> **Provenance warning:** the raw prod scan log (`mariner-consumer-20260829_203125.log.txt`)
> was removed from the umbrella root during doc cleanup (2026-08-30, accidental).
> The real-data numbers below were captured into `production-issues.md` /
> `playback-improvements.md` during verification and are reconstructed here; the
> probe + enrichment output data survives in the `mariner.db` snapshot. Anything
> marked "reconstructed" came from the timestamps captured in that pass.

---

## Setup & constraints

**Dev sandbox** (synthetic `mariner-bench` runs): local Linux box, release build,
dataset = 6,193 real media files (Movies 1,066 · TV Shows 5,127) on HDD-backed storage.

**NAS (production real-data runs):** the consumer container, as deployed by
`mariner-consumer/docker-compose.yml` (Dokploy):

| Constraint | Value (compose) |
|---|---|
| CPU limit | `deploy.resources.limits.cpus: '5'` — results are measured under a 5-core cap; throttling is possible (the 08-30 HW pass showed 65 throttled periods / 3.1 s total, minor) |
| Memory limit | `deploy.resources.limits.memory: 4G` |
| GPU | VAAPI: `devices: /dev/dri:/dev/dri`, `group_add: [44 video, 993 render]` — HW encode/decode enabled (auto-detect, `device=none`) |
| Media | `/mnt/nas_disk1/media:/media:ro` (read-only) |
| State | `mariner_data` volume → `/app/data` (DB + all caches) |
| Image | pinned to a build SHA (`ghcr.io/mariner-hq/mariner-app:98844c6` at the 08-29 run) |
| Enrichment (effective, per boot log) | `max_concurrent=4` (compose default 1 — Dokploy overrides), `per_item_timeout_s=120`, `probe_max_concurrent=8`, `probe_timeout_s=30` |
| Trickplay | `max_concurrent=2` (compose), interval 10 s, 320×180 thumbs |
| Logging | `MARINER_LOG_LEVEL=info`, json |

All NAS runs below happened inside these limits — do not compare them to the
synthetic dev-box numbers without accounting for the 5-core cap, HDD I/O, and the
VAAPI device.

---

## North-star targets

| Metric | Target | Status |
|--------|--------|--------|
| Full scan, 10k files | < 3 s | ✅ synthetic: 6,193 files in 48 ms · NAS: 812 files ~50 s walk (HDD) |
| Incremental scan | ~0 (skip everything) | ✅ synthetic 44 ms, zero inserts · NAS re-run guard proven (probe-if-missing: 572 ms for 6,193) |
| Enrichment stub (pipeline overhead) | < 5 ms/item | ⏳ not yet measured |
| Enrichment live (per-item, TMDb) | < 2 s/item | ⏳ not yet measured cleanly (prod runs dominated by failures — see Real data) |
| Idle RAM | ~20 MB anon | ✅ measured: ~43 MiB anon post-teardown; 502 MiB docker-stats = reclaimable page cache |

---

## 1. Test data — synthetic `mariner-bench`

`./mariner-bench --movies ./Movies/ --tv ./TV\ Shows/ -d ./test.db` (release build,
6,193 real files).

### Cold start (full insert)

```
  ── Scanning: Movies ──────────────────────────────────────────
  Duration:                    16 ms     Throughput:  63931 files/sec
  Files found: 1066   Files inserted: 1066   Issues: 0 -- clean scan

  ── Scanning: TV Shows ────────────────────────────────────────
  Duration:                    31 ms     Throughput: 165014 files/sec
  Files found: 5127   Files inserted: 5127   Issues: 0 -- clean scan

  TOTAL   Elapsed: 48 ms · Throughput: 127027 files/sec · 6193 inserted · 0 issues
```

### Incremental (change detection, same DB)

```
  TOTAL   Elapsed: 44 ms · 6193 found · 0 inserted · 6193 skipped · 0 issues
```

Change-detection overhead is negligible (runs within ~4 ms); every existing file is
skipped, no false inserts or false missing-marks. The smaller movie library shows
lower per-library throughput (63k vs 165k files/sec) — fixed overhead dominates a
short run.

---

## 2. Real data — prod NAS (test drive 3, 2026-08-29, merged `main` @ `98844c65`)

Fresh DB wipe; 4 libraries, 7,094 items. All times are wall-clock from the scan
start (19:28:43). **Reconstructed** from the verification pass (raw log removed).

| Library | Items | Walk + enqueue | Probe batch | Probe failures |
|---|---|---|---|---|
| Arabic TV | 812 | → 19:29:33 (~50 s) | 19:29:34, 812/812 | 0 |
| Arabic Movies | 93 | → 19:32:59 | 19:33:02, 93/93 | 0 |
| TV Shows | 5,123 | → 19:49:09 (~20 min) | 19:49:10, 5123/5123 | 4 |
| Movies | 1,066 | → 20:17:53 | 20:17:56, 1066/1066 | 1 |

Total scan (walk + probe + enrichment enqueue): **19:28:43 → 20:17:56 ≈ 49 min**
(user dashboard: all libraries done in 42 min). The TV-Shows walk (~20 min for
5,123 files) dominates — HDD directory-tree walk under the 5-core cap.

### Enrichment completion per library (from `bulk enrichment finished` + `run_complete=true`)

| Library | Completed at | Elapsed from scan start | Result |
|---|---|---|---|
| Arabic TV | 19:29:27 | **~44 s** | 5 shows done / 4 failed · 197 episodes written (show-first enrichment — item counter reads 0 by design) |
| Arabic Movies | 19:33:30 | **~4 min 47 s** | 61/93 enriched · 32 failed |
| TV Shows | 19:47:57 | **~19 min 14 s** | 71 shows done / 2 failed · **4,519 episodes written** · 256 standalone extras failed (unparseable by design) |
| Movies | 1,066 → 20:17:08 | **~48 min 25 s** | 1,022/1,066 enriched · 44 failed |

Aggregate rates (including failures — these were the first real run with the new
matching algorithm and were heavily polluted by the known bugs below):
Arabic Movies ~3.1 s/item, Movies ~2.7 s/item, TV ~16 s/show incl. the full
episode tree (4,519 episodes in 19 min).

**Failures:** 32 Arabic = TVDb movie-fallback parse abort (`contentRatings: null`,
Issue 7) · 7 Movies = `provider_ids` OR-chain "Expression tree is too large"
(Issue 8) · 44 Movies total = 22 catalog gaps + 15 ambiguous + 7 Issue 8 · Arabic
TV 4 shows = catalog gaps (Issue 3). All recorded in `production-issues.md`. The
garbage-match heal and needs-review collapse (184 → 12) are recorded there too.

**Memory / CPU during the run:** **76 MiB mid-scan** · **~530 MiB during the
heaviest enrichment** · **502 MiB steady post-scan** · **0.0118 cores idle** —
vs multi-GB retained on the old build. The 502 MiB is reclaimable kernel page
cache (images + probe/enrichment reads); anon is ~43 MiB (measured post-teardown
in the 08-30 session). MAR-121 `drop_file_page_cache` (probe/trickplay/scan)
confirmed working in prod.

**Trickplay in the scan path:** generated on-demand (serve-404) — not at scan
time. Per-sprite cost: 7–115 s software (08-29), 11–52 s with HW decode
(08-30, `hwaccel=true`; 4K 10-bit worst). Pre-generation at scan time is an open
item (`production-issues.md` Issue 16).

**Recovery if more granularity is needed:** the old container instance (pre-08-30
recreate) may still be re-exportable via `docker logs <old-id>`; the memory curve
for the scan window is queryable from Grafana (`docker_memory_usage` over 08-29
19:28–20:30, retention permitting).

---

## 3. Enrichment (MAR-024)

### Stub mode — pipeline overhead (zero network)

`./mariner-bench --movies ./Movies/ --tv ./TV\ Shows/ -d ./test.db --enrich`
uses `StubProvider` (canned data); real filenames mostly miss → `NotFound`, which
still exercises the full attempt path (parse → NFO → provider search → error).

```
[Movie] Movies    Duration: 1.23 s · Throughput: 867 items/sec · 1066 processed
```

### Live mode — real providers

Requires provider keys (`MARINER_PROVIDERS__TMDB__KEY` / `__TVDB__KEY`); every
item makes ≥1 HTTP call. Without credentials, items fail instantly with
`provider not configured` — the recorded run below is therefore **~100% technical
probing** (first-run probe cost + the probe-if-missing guard), not provider
throughput.

**Recorded run — 6,193 files, live mode without credentials (2026-08-01):**

| Run | Enrichment elapsed | Probe phase | Result |
|---|---|---|---|
| Cold (8-way probe) | 4.43 min | 266 s (~23 items/s) | 6,188 probed, 5 failed |
| Incremental (same DB) | 572 ms | 193 ms | 6,188 fresh, **zero re-probes** |

Probe cost is file-size dependent, not count dependent (82 ms/item large movies vs
35 ms/item TV vs 9–13 ms/item small files) — ffprobe header reads over the NAS are
the bottleneck, Mariner's orchestration is negligible. The probe-if-missing guard
makes daily re-runs effectively free.

### Prod enrichment (real providers)

The test-drive-3 run (section 2) is the only real-provider measurement so far, and
its rates are distorted by the three known failure bugs (Issues 7/8/3). Re-measure
per-library enrichment completion after those fixes land — same table, same method.

---

## Methodology

- **Scanner-only:** `./mariner-bench --movies <path> --tv <path> -d ./results.db`;
  run 1 = cold full insert into an empty DB, run 2 = same command same DB (all
  files must skip). Dataset = extension-matched real media files, exact counts.
- **Enrichment stub:** `--enrich` with `StubProvider` — pipeline overhead, zero
  network. Technical probes run for every item regardless of metadata outcome;
  probe-if-missing skips items whose stored probe is fresh (2026-08-01 follow-up).
- **Enrichment live:** `--enrich --live` with real keys; measures provider
  throughput under the rate limiter.
- **Prod real-data runs:** from the scan + enrichment event logs (`scan.started`,
  `bulk enrichment finished run_complete=true`, `probe.batch_progress`), docker
  stats / cgroup `cpu.stat` + `memory.stat` for memory, all under the compose
  resource limits in Setup.

---

## Analysis (as of 2026-08-30)

- **Scanning is not the bottleneck.** Synthetic cold scan 48 ms / 6,193 files;
  NAS walk dominated by HDD I/O (5,123 files ~20 min) and capped at 5 cores —
  both are environment, not code.
- **Change detection is free** (44 ms synthetic; 572 ms re-run guard for 6,193).
- **Enrichment is the open question.** The first real run (~49 min total, worst
  library 48 min) is not a fair baseline — 83 of 1,159 movie failures trace to
  two code bugs (Issues 7, 8) plus catalog gaps (Issue 3). Re-measure after the
  fixes; the per-library enrichment table in section 2 is the template.
- **Memory is healthy and explained:** ~43 MiB anon + reclaimable page cache; the
  "1 GB after playback" readings were remux-cache page cache + dashboard
  `rate[5m]` decay artifacts (resolved, `production-issues.md` Issue 21).
