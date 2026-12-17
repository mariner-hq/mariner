# Mariner fuzz harness

Standalone [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) targets for the
parsers that consume **untrusted input**: library filenames, browse-filter JSON,
HTTP `Range` headers, HLS path segments, NFO sidecars, FTS search text, and
theme packages.

This crate is deliberately **not** a member of the main Cargo workspace. It has
its own `[workspace]`, its own lockfile and its own nightly profile, so building
it never touches `cargo build --workspace` and fuzzing is never a PR gate.

## Schedule policy (non-gating)

Fuzzing runs **scheduled, never on a pull request** in
`.github/workflows/fuzz-chaos.yml`:

- Nightly cron at 03:17 UTC plus `workflow_dispatch` on GitHub-hosted
  `ubuntu-latest`; the workflow installs the pinned nightly and `cargo-fuzz`
  versions declared at the top of the file.
- A matrix job per target (all seven, `fail-fast: false`), each with a bounded
  `-max_total_time=600` and `-rss_limit_mb=4096` budget, so a run cannot grow
  without limit.
- On failure or cancellation the crash inputs under `fuzz/artifacts/` and the
  run log are uploaded as workflow artifacts (retained 30 days); new corpus
  entries are merged via `cargo fuzz cmin` and only committed deliberately,
  keeping the seed corpus small.
- `scripts/verify.sh` and `.github/workflows/ci.yml` do **not** call this crate;
  the workflow is non-gating and never runs on PRs.

## Toolchain

```sh
rustup toolchain install nightly
cargo install cargo-fuzz
```

## Run a target

From the repository root (cargo-fuzz locates `fuzz/Cargo.toml`):

```sh
cargo +nightly fuzz run naming
cargo +nightly fuzz run filter_tree
cargo +nightly fuzz run range
cargo +nightly fuzz run hls_path
cargo +nightly fuzz run nfo_xml
cargo +nightly fuzz run fts_match
cargo +nightly fuzz run theme_package
```

Compile only:

```sh
cargo +nightly fuzz build
# or, without cargo-fuzz:
cargo +nightly check --manifest-path fuzz/Cargo.toml --bins
```

Useful flags: `-max_total_time=600` (seconds), `-rss_limit_mb=4096`,
`-jobs=4 -workers=4`. Reproduce a crash with
`cargo +nightly fuzz run <target> fuzz/artifacts/<target>/<crash-file>`.

## Targets and invariants

| Target | Production entry point | Injected input | Invariant |
|--------|------------------------|----------------|-----------|
| `naming` | `mariner_naming::parse_filename` | raw OS bytes + lossy UTF-8, all four `LibraryType`s | never panics; may return `None` |
| `filter_tree` | `serde_json` → `FilterNode`, `validate_filter_node` | arbitrary JSON bytes | never panics; malformed/invalid trees return `Err`/`None` |
| `range` | `StreamService::parse_range` | arbitrary `Range` header text | never panics; explicit headers never mean `Full`; every `Partial` window is `start ≤ end < file_size` |
| `hls_path` | `resolve_session_file_path`, `is_valid_session_id` | arbitrary path segment | accepted paths stay inside the session dir, with no `..` component and no NUL; accepted ids are UUIDs |
| `nfo_xml` | `mariner_providers::import` | arbitrary XML/bytes | never panics; hostile XML is an `NfoError` |
| `fts_match` | `mariner_db::models::media_item::fts_query` | arbitrary search text | `None` or a canonical quoted `MATCH` string with ≤ 16 tokens and no raw operator/quote |
| `theme_package` | `mariner_core::services::theme::parse_manifest` | arbitrary JSON manifest | never panics; accepted manifests satisfy the schema and contract limits |

### Harness-only wrappers

- `nfo_xml`: the public import API is `import(path: &Path)`; there is no
  in-memory `parse_xml`. The target writes each input to one reused file in the
  OS temp dir and calls `import`, so it pays one I/O round trip per iteration.
  Adding a `parse_xml(&str)` seam to production is out of scope for this
  harness; do it as a separate change if NFO throughput ever matters.
- `naming`: on Unix the target builds a `Path` straight from the raw bytes
  (`OsStr::from_bytes`); on non-Unix it fuzzes the lossy UTF-8 reading only.

## Seed corpus

Seeds live under `fuzz/corpus/<target>/` and are committed:

- `naming`, real-world movie/TV/music filenames, multi-byte UTF-8, the
  `ß`/`SS` case-folding regression, a nested path.
- `filter_tree`, clauses, an `in` list, and a nested AND/OR group matching
  `FilterNode`'s serde shape.
- `range`, closed/open/suffix ranges, a single byte, wrong unit, malformed.
- `hls_path`, manifests, variant playlists, parent/absolute/percent-encoded
  traversal attempts, a valid session UUID.
- `nfo_xml`, the Example Title/minimal fixtures from `crates/providers/src/nfo.rs`,
  an unsupported `<episodedetails>` root, malformed XML.
- `fts_match`, plain, punctuation, unicode, operator-looking text, and the
  token cap.
- `theme_package`, a minimal valid manifest, a token+CSS package, and rejected
  shapes (mirrors the `themes/*.json` schema).

Small seeds only: keep each file well under a few hundred bytes and regenerate
with `cargo fuzz cmin` after a long run.

## Clippy / lint note

The crate is outside the workspace, so the workspace `clippy`/`fmt` gates do
not see it. Format it explicitly:

```sh
cargo fmt --manifest-path fuzz/Cargo.toml --all
```
