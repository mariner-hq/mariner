# ADR-073: Workspace crate boundaries

`mariner-core` has grown into a single crate that mixes orchestration with
leaf concerns (ffmpeg process control, metadata providers, filename
parsing, marker detection, persistence). The dependency direction is
enforced only by convention, and a change to one leaf recompiles
everything. This ADR splits the workspace into one crate per concern with a
strictly downward dependency graph. It supersedes ADR-021's coarse
layer rule with an explicit edge list, and replaces ADR-023's
`pub(crate)`-repository mechanism (see the amendments to both).

## Target graph (dependency direction is downward only)

```
mariner (bin)
  mariner-api
    mariner-core            orchestration and application services
      mariner-db            models, repositories, browse_query, WriteActor, pool init
      mariner-providers     MatchProvider/FieldEnricher/ArtworkFetcher, Gateway, providers, pacing, http client, nfo
      mariner-media         ffprobe/ffmpeg process layer: probe, hardware, HLS/transcode/remux/trickplay/subtitle process, audio-window PCM extract
      mariner-markers       detection algorithm (pure)
      mariner-naming        filename parser (pure)
      mariner-types         ids (ADR-024 newtypes), shared enums, persisted/interchange structs
```

## Rules

1. **Direction:** `bin -> api -> core -> leaves -> types`. Leaves never
   depend on each other, on core, or on api. `mariner-bench` depends on the
   narrowest crates it needs.
2. **Core is the composition root.** It maps leaf results, persists through
   db, and publishes events. Leaves return plain data; they never touch the
   `EventBus` or `AppState`.
3. **Each leaf owns its config section struct + `Default` + serde.** Core's
   `Config` composes the sections; env overlay, validation, precedence,
   `EDITABLE_SETTINGS`, `ConfigStore`, and `find_setting_def` stay in core.
   Core re-exports the errors `ApiError` maps.
4. **Leaf contract:** builds and tests with no other Mariner crate besides
   `mariner-types`; no database except db; no network except providers; no
   subprocess except media. `mariner-media` carries an explicit **tokio
   exception**: it may expose `tokio::process` handles in public signatures
   (e.g. `TranscodeSession::take_stdout -> tokio::process::ChildStdout`,
   `HlsTranscodeHandle`).
5. **`api` depends on `core` only**, and only through explicit type-level
   `pub use` lines (no globs, no module re-exports, no `repo` paths). The
   binary-only items live in a core-defined `boot` module re-exported by
   name (`init_pool`, `init_event_pool`, `MIGRATOR`, `DbError`, `WriteActor`
   spawn, `check_external_tools`, plus the config/app-setting helpers the
   binary needs). A checked-in script (`scripts/check-crate-graph.sh`, `cargo
   metadata` plus an allowed-edge table) fails on any edge outside the table
   above, and asserts `crates/api` never references `mariner_core::boot`.
   Production `api` therefore reaches db only through core's explicit
   type-level `pub use` lines; repository functions are exposed to test code
   alone, behind core's `test-utils` facade (rule 8). Repos are `pub` inside
   db; the crate graph plus the boot guard is the enforcement.
6. **Persisted => types.** Any type embedded in a db model, column, or JSON
   blob lives in `mariner-types` (interchange tier).
7. **Earning a crate (ADR-059 logic):** a second consumer, isolating heavy
   or niche dependencies, a pure algorithm with a large test corpus, or
   measured compile pain. Features are not a reason. No `mariner-util`
   unless two leaves genuinely need the same function with no natural owner.
8. **`test-utils` (ADR-018)** stays the single mechanism, now per crate; db
   owns the seed factories, media owns subprocess fixtures. Core's
   `test-utils` feature forwards to db and media and re-exports them as the
   single facade, so `api` keeps its dev-dependency on core alone. The bench
   exception in ADR-018's amendment is retired when bench no longer needs
   core's `test-utils`.
9. **`mariner-types` and sqlx.** `id_type!` implements `sqlx::Type`/`Encode`/
   `Decode`, and `MarkerKind`/`MarkerSource`/`DetectionMethod`/`LibraryType`
   also carry sqlx impls. Because the orphan rule forbids db from
   implementing sqlx traits for types' structs, all those impls live in
   `mariner-types` behind an **optional `sqlx` feature that only db turns
   on**. `mariner-types` is plain data: no I/O, no logic beyond constructors
   that enforce invariants.
10. **Unchanged:** single binary (ADR-001/029), no second binary in
    `mariner`, workspace-level `[workspace.dependencies]` pinning for every
    shared dependency.
11. **Shared functions** live with their owner, never in a leaf-to-leaf
    edge: `normalize_genre_name` -> db; `stable_hash` -> markers;
    `normalize_title` -> providers (core's `system::normalize_folder_name`
    calls it). Put a function in `types` only if it enforces an invariant.

## Consequences

- A leaf change rebuilds only that leaf and its dependents, not the whole
  server.
- The graph is machine-checked: `scripts/check-crate-graph.sh` (wired into
  `scripts/verify.sh` and CI) rejects any edge outside the table above.
- This is a pure restructure: no API, schema, config-key, or behavior
  change. The OpenAPI spec and generated client carry byte-identical
  *routes and schemas*; their prose descriptions may drift only where a doc
  comment was reworded (they are regenerated, never hand-edited).

## Amendments recorded

`mariner-subtitles` is not in the graph yet. It is extracted when MAR-111
makes subtitle conversion native; until then subtitles stay split between
core (discovery, sidecar parsing) and `mariner-media` (ffmpeg
extract/convert).

**Amendment (2026-10-04, process halves landed):** the 6b cut is complete. The
marker audio/black-run extractor now lives in `mariner-media::markers`, the HLS
playable-content ffprobe probe in `mariner-media::hls`, the download rendition
mux in `mariner-media::transcode`, and the ffmpeg encoder/container name maps in
`mariner-media::transcode`. `core` no longer spawns any subprocess in production;
`mariner-media` is the sole process owner, so the rule-4 exception is retired.
`BlackRun`, `refine_run_start`, and the `START_REFINE_*` constants live in
`mariner-types` (shared by the detector and the extractor).

**Amendment (2026-10-04, under ADR-075):** this ADR remains the crate-scale
detail (the edge table and its machine check). ADR-075 is the central code-
organisation rule and covers the other two scales — bounded-context grouping of
modules and decomposition of God modules — with the same path-stability
guarantee. Read both together.

**Amendment (2026-10-04, types helpers):** rule 9's "no logic beyond
constructors" is relaxed to permit small, dependency-free pure helpers that
enforce or derive invariants over the shared data: `content_restriction`
(rating levels + `ContentRestriction`), `probe::classify_chapter`,
`normalize_name`, and the date/text helpers in `helpers`. They are shared by
more than one leaf and have no natural single owner.

**Amendment (2026-10-04, subtitle providers):** `mariner-providers` is
re-chartered from "metadata sources" to **external content providers**. It now
hosts two provider families under one crate and one network/HTTP/pacing/error
framework: `providers::metadata::*` (TMDb/TVDb/…) and `providers::subtitles::*`
(OpenSubtitles/…). Subtitle search/download is another provider family — the
same shape as adding MusicBrainz — so no second network crate and no new edge
are required; the crate already depends only on `mariner-types`.

`mariner-subtitles` remains reserved (per the earlier amendment) for **native
text conversion** (SRT/ASS/VTT → WebVTT) and pure discovery helpers, with no
network and no DB. It is not extracted yet; this PR lands the provider family
and the foundation work in the existing `db`/`core`/`media`/`api` split.

**Amendment (2026-10-04, `mariner-subtitles` landed):** `crates/subtitles`
(package `mariner-subtitles`) now exists: pure native SRT/ASS→WebVTT text
conversion (`to_webvtt`), depending only on `mariner-types`. The edge
`mariner-core -> mariner-subtitles` is added to the table and enforced by
`scripts/check-crate-graph.sh`. Container extraction and bitmap handling stay
in `mariner-media`; sidecar-stem matching and language-code recognition remain
in `mariner-media::subtitles` for now (moving them is a later step).
