# Testing & test-depth tooling

Mariner has one test entry point, `scripts/verify.sh` (ADR-032), and extra
depth layers behind it: **nextest** for the fast, complete test run,
**Miri** for undefined-behaviour detection on the pure-Rust crates,
**criterion** for report-only micro-benchmarks, and scheduled **fuzz + chaos**
runs for parser crashes and lifecycle faults. This page is the map: what runs,
where it runs, and what is deliberately *not* a gate.

Everything here is additive to the ADR-013 "testing is mandatory" rule. None of
it replaces a test, and none of it changes production code.

## What runs where

| Layer | Entry point | PR / push | Scheduled | Blocking? |
|---|---|---|---|---|
| Workspace tests + coverage floors | CI: `rust-coverage-build` → `rust-test-shard` ×6 → `rust-coverage-merge`; local: `scripts/verify/rust-coverage.sh` | yes |, | **yes** |
| Doc tests | CI job `rust-doc-tests` (`cargo test --workspace --doc`) | yes |, | **yes** |
| Container OS-package CVE scan | `.github/workflows/ci.yml` (CI job `container-deps`) | on Docker/manifest changes | daily (`security-baseline.yml`) | advisory on PRs; **yes** for release |
| Web production dependency audit | `scripts/verify/web-audit.sh` (CI job `web-audit`) | on lockfile changes | daily (`security-baseline.yml`) | advisory on PRs; **yes** for release |
| Nextest runner (local / scoped) | `scripts/verify/rust-nextest.sh` | via `verify.sh` when installed |, | yes, when selected |
| `cargo test` fallback | `scripts/verify/rust-test.sh` | when nextest is absent |, | yes, when selected |
| Miri (UB in pure-Rust crates) | `.github/workflows/miri.yml` | **no** | Mondays 04:17 UTC | **no** (non-gating) |
| Criterion micro-benchmarks | `.github/workflows/benchmarks.yml`, `crates/mariner-bench/benches/` | **no** | Mondays 03:43 UTC | **no** (report-only) |
| Fuzz targets + chaos scenarios | `.github/workflows/fuzz-chaos.yml`; local: `cargo +nightly-2026-11-28 fuzz run <target>`, `bash scripts/chaos.sh` | **no** | Nightly 03:17 UTC | **no** (non-gating) |
| OpenAPI breaking-change diff | `scripts/verify/openapi-breaking.sh` (CI job `openapi-breaking`) | PRs only |, | **yes** unless PR has `api-breaking-change` label |
| Cross-version upgrade fixtures | `scripts/verify/migration-upgrade.sh` (CI job `migration-upgrade`, scoped to migrations/DB changes) | yes, when migrations/`crates/db/` change |, | **yes for those PRs** |
| Backup create → restore drill | `scripts/backup-restore-drill.sh --binary <mariner>` (also run by `scripts/release.sh` host smoke tests) | pre-tag release checklist |, | **yes before tagging** |

The Rust test gate is **build once, shard, merge**: `rust-coverage-build`
produces one instrumented nextest archive, six `rust-test-shard` jobs execute
disjoint partitions and upload their profraw, and `rust-coverage-merge`
downloads the archive and profiles, extracts the archived binaries, and
enforces the same thresholds (84 regions / 77 functions / 85 lines). A failing
shard fails the workflow before the merge runs, so a green merge can never hide
red shards. `rust-doc-tests` runs in parallel because nextest cannot run
doc-tests. The CI-only helpers are `scripts/ci/rust-coverage-*.sh`; the local
`scripts/verify/rust-coverage.sh` remains the full single-process equivalent
used by `verify.sh`.

The container and web dependency scans are **advisory on PRs** and block only
on the daily `security-baseline.yml` workflow and at publish. They depend on
external feeds (Debian, Trivy, npm, RustSec), so making them required on every
PR would turn an unrelated change red when an upstream advisory lands. On PRs
they run only when their inputs change (`Dockerfile`/Cargo manifests, or the
web manifest/lockfile); the scheduled run is the release signal, and a failure
opens or updates one issue.

## Cross-version upgrade and backup/restore verification

**Upgrade fixtures.** Every released version is represented by a tiny,
synthetic SQLite fixture checked in under
`crates/db/tests/fixtures/upgrade/` with a manifest mapping released tags to
fixture files (releases with identical migration sets share one file).
`scripts/verify/migration-upgrade.sh` validates the manifest against the git
tags and runs the ignored `upgrade_fixtures` integration test
(`cargo test -p mariner-db --test upgrade_fixtures -- --ignored`), which opens
a copy of each fixture with the current embedded migrator and asserts:

- all current migrations apply and `_sqlx_migrations` reaches the current count;
- representative key rows survive unchanged (users, profiles, libraries, items,
  metadata, playback state, favorites, subtitles, markers, trickplay, settings);
- `PRAGMA quick_check`, `PRAGMA integrity_check`, and `PRAGMA foreign_key_check`
  are clean;
- the resulting schema matches a fresh current database.

The gate runs in CI only when migrations or `crates/db/` change, so it blocks
only those PRs. Before tagging a release, record the new migration set with
`python3 scripts/build-upgrade-fixtures.py --record-release vX.Y.Z` (or
`--record-tag` for an existing tag) and commit the fixture/manifest update;
`--check` verifies every git release tag is covered.

**Legacy checksum reconciliation.** The 0.1.0–0.2.1 releases shipped the 18-file
baseline with a comment pointing at the old `scripts/schema/0.1.0.schema` path
(only that comment differs from the current baseline files). SQLx checksums the
full SQL text, so the migration runner reconciles that exact comment-only
difference at boot before running migrations; any other checksum mismatch
still fails with `VersionMismatch`.

**Backup create → restore drill.** `scripts/backup-restore-drill.sh --binary
<path>` is the binary-level pre-tag check. It runs hermetically with a temp
config, synthetic data, and stub `ffmpeg`/`ffprobe`: registers an admin, seeds
a library, creates a backup through `POST /api/v1/backups`, mutates the live
DB, requests a restore, restarts the real binary (applying the pending restore
atomically), and verifies the restored DB opens, integrity/FK checks pass, the
migration ledger and schema object counts match the checked-in snapshot, core
table counts match the backup, and the post-backup mutation was rolled back.
The drill removes the ownership file and checks that startup stops with the
pending request intact. It then takes snapshot storage offline for a restart, verifies a newer
write survives its return, and explicitly reschedules the restore. It also
substitutes a different valid snapshot at the authorized path, verifies that
newer writes survive both the substitution and the original file's return,
then explicitly requests the original snapshot again. A separate
restart preserves operator files in an unowned restore directory. Three more
boots check that missing and zero-byte databases cannot trigger fresh setup
after legacy quarantine.
`scripts/release.sh` calls it as part of the host smoke tests before artifacts
are produced; `--skip-smoke` is the only way to skip it. Restore staging uses a
temp sibling plus atomic rename. The one-use authorization is consumed before
copying; tests verify newer progress survives two restarts after copy, rename
or cleanup errors and that explicit rescheduling works (covered in
`crates/core/src/services/ops/backup.rs`; failed/interrupted migrations are
covered in `crates/db/src/db.rs`).

## Nextest

`cargo-nextest` runs every test in its own process, reports every failure in a
single pass (`--no-fail-fast`), and is noticeably faster than `cargo test` on
this workspace (2,217 tests in ~29 s on a dev box, 2026-11-29).

```bash
cargo install cargo-nextest --locked   # or https://get.nexte.st/
bash scripts/verify/rust-nextest.sh    # nextest + doc-tests
bash scripts/verify/rust-test.sh       # the documented fallback (cargo test)
```

- **Doc-tests.** nextest cannot run doc-tests
  ([nextest-rs/nextest#16](https://github.com/nextest-rs/nextest/issues/16)),
  so `rust-nextest.sh` and the nextest path in `rust-coverage.sh` run
  `cargo test --workspace --doc` as a second step. Keep that step: the
  workspace has 3 executed doc-tests plus 7 `ignore`d ones (2026-11-29).
- **Fallback.** `rust-test.sh` stays `cargo test --workspace`. It needs no
  extra toolchain, and `verify.sh` picks it automatically when `cargo-nextest`
  is not on `PATH`. A green `rust-test` run and a green `rust-nextest` run
  cover the same tests.
- **CI pin.** The coverage jobs install `cargo-llvm-cov@0.9.1` and
  `cargo-nextest@0.9.152` through the pinned `taiki-e/install-action@v2`.
  Bump them in the same PR that changes the archive/shard contract, the
  thresholds, or relies on a newer runner/archive feature.

## Miri

Miri interprets the test binaries and catches undefined behaviour that native
runs hide (out-of-bounds reads behind a pointer, uninitialised memory, invalid
aliasing). It is ~10 to 100× slower, so it runs **scheduled and non-gating**
(`.github/workflows/miri.yml`) on a pinned nightly, never on a PR.

| Crate | Scope | Status (nightly-2026-11-28) |
|---|---|---|
| `mariner-types` | ids, enums, serde/theme contracts | **green**, 45 tests, ~6 s |
| `mariner-naming` | filename parser | **green**, 64 tests, ~11 min with `PROPTEST_CASES=8` |
| `mariner-markers` | intro/credits detection | **excluded**, see below |

**Why `mariner-markers` is excluded.** Two costs, both documented so the
exclusion can be revisited:

1. *Non-deterministic floats.* Its
   `fingerprint_is_deterministic_and_discriminates` test hashes the same PCM
   twice and expects identical hashes; under Miri's default float model the two
   calls disagree (`same PCM must produce identical hashes`,
   `crates/markers/src/lib.rs`). By default Miri adds random rounding error to
   float operations that have no guaranteed precision (see Miri's
   `-Zmiri-deterministic-floats`), and the fingerprint path is FFT + `ln` +
   threshold comparisons. With `MIRIFLAGS=-Zmiri-deterministic-floats` the test
   passes (verified 2026-11-29, 83 s for that one test); the test is green under
   `cargo test`/`cargo-nextest`, so this is a Miri float model issue, not a
   product bug.
2. *Runtime.* The rest of the detection suite exceeds 25 minutes under the
   interpreter (measured with the fingerprint test skipped). A weekly matrix job
   that long is noise for the value it adds.

To re-enable the crate, add it back to the matrix with
`MIRIFLAGS: -Zmiri-deterministic-floats` and a timeout above the measured
runtime, ideally after the fingerprint moves to integer-only arithmetic.

**Why `mariner-naming` is not bit-for-bit fast.** Its property tests default to
256 cases; the workflow sets `PROPTEST_CASES=8` because Miri is the slow axis
here. The exhaustive property run stays on `rust-nextest`.

Crates that spawn processes, use async runtimes, or touch FFI (`media`, `db`,
`core`, `api`, `providers`, `mariner`, `mariner-bench`, `mariner-chaos`,
`mariner-chaos`) are out of scope for now: Miri cannot execute subprocesses,
and the external-FFI calls are unsupported.

**Bumping the nightly.** Change `MIRI_NIGHTLY` in
`.github/workflows/miri.yml`, then locally:

```bash
rustup toolchain install nightly-YYYY-MM-DD --profile minimal --component miri,rust-src
PROPTEST_CASES=8 cargo +nightly-YYYY-MM-DD miri test -p mariner-types --lib
PROPTEST_CASES=8 cargo +nightly-YYYY-MM-DD miri test -p mariner-naming --lib
```

If a crate starts failing because of a genuine UB report, file it and fix it,
the scheduled job being red is the whole point of it being non-gating.

## Criterion micro-benchmarks

The harness is `crates/mariner-bench/benches/filename_parse.rs`; the parser
runs once per scanned file and is the pure, allocation-heavy string work that
represents the hot path. It is **report-only**: no wall-clock assertion, no
threshold, no CI gate. Timing on shared runners is too noisy to block a PR on,
and ADR-009 already defines the process, record before/after numbers in
[`docs/benchmarks.md`](benchmarks.md).

```bash
cargo bench -p mariner-bench --bench filename_parse
# save a named baseline, then compare a later run against it:
cargo bench -p mariner-bench --bench filename_parse -- --save-baseline main
cargo bench -p mariner-bench --bench filename_parse -- --baseline main
```

### Baseline format

Criterion writes one directory per benchmark under

```
target/criterion/<group>_<function>/<baseline>/
  estimates.json   # median, mean, slope, MAD, R²; the machine-readable summary
  sample.json      # per-iteration timings
  benchmark.json   # group/function/throughput metadata
  tukey.json       # per-sample outlier classification
```

With criterion 0.8 the group id and function id are flattened into one
directory name (`naming/parse_filename` × `movie/scene-release` →
`naming_parse_filename/movie_scene-release/`), and `<baseline>` defaults to
`base` or whatever `--save-baseline` named. **Baselines are not committed**,
they are large, machine-specific, and noisy. The committed record is the
results table in [`docs/benchmarks.md`](benchmarks.md): date, commit, machine,
and the criterion median for each case. The scheduled workflow (Mondays 03:43
UTC) runs the same bench with `--save-baseline scheduled` and uploads
`target/criterion` as a 90-day artifact, so a trend exists even when nobody
runs it locally.

Adding a benchmark: put it in `crates/mariner-bench/benches/`, register a
`[[bench]]` block with `harness = false` in `crates/mariner-bench/Cargo.toml`,
and keep it out of the timing-gate conversation, it is evidence, not an
assertion.
