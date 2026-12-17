# Mariner -- Agent Instructions

## Founding premise (the first ADR: unnumbered; read first)

**Mariner is pre-1.0, with public releases in use.** There are real users,
deployed servers, and databases/configs that must keep working. That means:
**no breaking changes between releases** (public APIs, DTOs, config keys,
schema and release artifacts stay compatible; extend them additively and
introduce a new version prefix or major version only with a migration path),
existing data migrates forward without loss, and **every line of code is
judged on code quality and architecture above all**. Compatibility is a
requirement, not a hack: when a clean architecture and a compatibility
constraint disagree, design an additive, versioned path instead of breaking
users. See the founding premise (the first, unnumbered ADR) in
`.agents/decisions/founding-premise.md`, it governs every ADR below.

## Repo structure
```
crates/
  core/         -- orchestration/application services (package `mariner-core`);
                  composes the leaves, mapping/responses/events live here
  api/          -- Axum HTTP layer (package `api`): streaming, OpenAPI spec
  mariner/      -- the binary crate; wires core + api into one executable
  types/        -- mariner-types: ids (ADR-024 newtypes), shared enums,
                  persisted/interchange structs (optional sqlx feature)
  naming/       -- mariner-naming: filename parser (pure)
  providers/    -- mariner-providers: metadata sources (TMDb/TVDb/...)
  media/        -- mariner-media: ffprobe/ffmpeg process layer (hls, transcode,
                  remux, trickplay, subtitles, probe, hardware)
  markers/      -- mariner-markers: pure intro/credits detection algorithm
  db/           -- mariner-db: models/repositories, write actor, pool init
  mariner-bench/  dev harness: scanner throughput + marker corpus (ADR-009)
                  (the crate graph is enforced by scripts/check-crate-graph.sh)
web/            -- React SPA (ADR-031): Vite + TypeScript + Tailwind;
                  built to web/dist, served by the binary at /. Large
                  features live in web/src/features/<name>/ (ADR-065) with
                  their components/, hooks/, lib/ and __tests__/ inside.
bin/
  gen-openapi.sh  -- regenerates openapi/spec.json from the binary (ADR-028/031)
openapi/
  spec.json       -- checked-in OpenAPI spec, source for the web API client
migrations/     -- sqlx migrations (SQLite schema)
docs/
  README.md        -- engineering doc index
  architecture.md  -- system's stable shape: crates, schema, flows, config, errors, repos
  testing.md       -- test strategy, nextest/Miri/criterion, CI gates
  benchmarks.md    -- measured performance, updated per ADR-009
  chaos.md         -- failure-injection harness and scenario matrix
  packaging.md     -- release process, SBOM, signing, multi-arch, ffmpeg decision
  security/        -- threat model
  plans/           -- gitignored local scratch; never published
.agents/
  context.md    -- agent-local working state (gitignored)
  decisions/    -- one architecture decision (ADR) per file; index in
                   decisions/README.md, founding premise in
                   decisions/founding-premise.md
  skills/       -- reusable agent skills (e.g. eagle-eye)
scripts/
  run.sh        -- pre-flight automation + hands off to the agent
  verify.sh     -- scoped post-task verification gate (ADR-032)
LICENSE-MIT
LICENSE-APACHE
```

User-facing documentation (install, configure, features, API guide, roadmap)
lives in the separate `mariner-docs` repository. `docs/` in this repository is
engineering documentation only.

## Agent skills

### Issue tracker

Issues live in It's a Plan, project `MAR`, through the `itsaplan` MCP server.
See `docs/agents/issue-tracker.md`.

### Triage labels

The tracker uses the five default triage state labels.
See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` at the root when present, and ADRs under
`.agents/decisions/`. See `docs/agents/domain.md`.

## Toolchain
Stable Rust channel for the Rust workspace (`crates/`). Cargo only there,
no JS tooling inside the Rust crates. The web UI (`web/`, ADR-031)
is a separate pnpm-managed TypeScript package that the Cargo workspace does
not touch. Don't reach for nightly features without an ADR justifying it.
- Build: `cargo build --workspace`
- Test: `cargo test --workspace`
- Format: `cargo fmt --all`
- Lint: `cargo clippy --workspace --all-targets -- -D warnings`
- Web install: `cd web && pnpm install`
- Web dev server: `cd web && pnpm run dev` (proxies `/api` to the binary on :7797)
- Web test: `cd web && pnpm run test`
- Web lint: `cd web && pnpm run lint`
- Web build: `cd web && pnpm run build` (produces `web/dist/`, served at `/`)
- API client regen after backend API changes: `bash bin/gen-openapi.sh && cd web && pnpm run codegen`

`scripts/verify.sh` auto-scopes to the packages your change touches
(ADR-032) and runs independent gates in parallel. Each gate is its own
script under `scripts/verify/` (`rust-check`, `rust-fmt`, `rust-clippy`,
`rust-test`, `rust-nextest`, `sqlx-offline`, `migration-schema`, `guards`,
`crate-graph`, `web-typecheck`, `web-lint`, `web-test`, `web-build`,
`openapi-drift`, `openapi-breaking`, `rust-coverage`, `web-coverage`) and can be run alone. Use
`--only=`, `--skip=`, `--serial`, or `--all` as needed. CI runs each gate
as its own job through the same scripts. Miri and criterion are scheduled,
non-gating workflows, see `docs/testing.md`.

## Before writing any code
1. Check `.agents/context.md` if present (agent-local, gitignored); the tracked
   state is the project tracker and the ADR index.
2. Read `.agents/decisions/README.md` (generated index) then the ADRs whose
   **Area** matches the task -- architecture decisions, follow without
   exception. ADRs use a fixed front-matter + `## Rule` / `## Enforcement`
   format; the index and enforcement registry are checked by
   `python3 scripts/adr/adr.py check`.
3. Pick the next issue from the project tracker and classify its scope
   (backend / frontend / mixed / infra) from what it touches. Scope decides
   which verification gates and doc-sync checklist apply when you finish.
   (Mapping: backend → rust+bridge, frontend → web, mixed → rust+bridge+web,
   infra → docs; see ADR-032 for scope classes.)
4. For any API/streaming/metadata task, check `docs/` and the `mariner-docs`
   repository for existing notes before inventing a protocol or provider shape
5. Read `docs/architecture.md` if your task touches schema, scanning,
   providers, error mapping, config, or data flow -- it describes the
   current state you're building on
6. Check `mariner.toml.example` when adding new config fields -- the example
   must reflect every field the `Config` struct supports
7. For web tasks, re-read ADR-031 (architecture + `### Frontend
   conventions`), ADR-033 (code organisation: components, state, theming,
   i18n) and ADR-032 (change scoping) before starting

## Conventions -- non-negotiable

### Core (crates/core)
Runtime-agnostic where possible. No `tokio` types leaking into public
  signatures unless genuinely required.
- Errors: `thiserror`-derived enums per module. No `anyhow` in `core`.
- No `unwrap()`/`expect()` outside `#[cfg(test)]` code.
Every metadata provider (TMDb, TVDb, MusicBrainz, ...) implements one
  common provider trait. New providers are additive. Never special-case
  one provider's response shape into shared scan/library logic.

### API (crates/api)
- Axum only. No Actix, no Rocket, no raw hyper server setup.
`anyhow` is allowed at this boundary, converted to proper HTTP error
  responses. Never leaked as a raw 500 with a debug string.
- Streaming/range-request handling goes through tower middleware, not
  hand-rolled per-endpoint.

### Database
- SQLite via `sqlx`, compile-time checked queries (`sqlx::query!`) for
  anything static. No Diesel, no SeaORM.
- Migrations live in `migrations/`, applied via `sqlx migrate` on startup.

### Web (web/)
- Generated API types only: `openapi/spec.json` and `web/src/types/api.ts`
  are generated artifacts, never hand-edited. Backend changes that alter
  routes, DTOs, or error variants MUST run
  `bash bin/gen-openapi.sh && cd web && pnpm run codegen` BEFORE verifying
  (ADR-028/031) and commit both regenerated files.
- Data fetching goes through the generated openapi-fetch client only, the
  structured `client` in `web/src/lib/client.ts` is preferred, wrapped in
  TanStack Query. No raw `fetch()` to API endpoints from components, no
  hand-written API shape interfaces.
- **Pages never import `lib/mock` or `lib/client` values**, they consume
  `hooks/use-*.ts` (mock-backed via `initialData` until the API swap, which
  then only touches hook bodies). Components receive data via props.
  Auth/session state lives only at the session boundary (use-auth, AuthGuard,
  auth-page redirect effects), never in data hooks or content pages.
  Query keys are centralized in `web/src/lib/query-keys.ts` (ADR-033 §4).
- The full convention set lives in ADR-031 (`### Frontend conventions`):
  `@/` alias, `import type`, zero type escapes (no `any` / non-null
  assertions), no floating promises, Vitest + Testing Library tests for
  every new hook/component/route. Those rules are enforced by
  `pnpm run lint` + `pnpm run typecheck` and gate every task, never
  disable a rule to silence a warning; fix the violation.
- Code organisation (component shape, state ownership, hooks vs context,
  theme tokens, i18n strings module) is ADR-033, read it before building
  any screen. Large features live in `web/src/features/<name>/` (ADR-065):
  the global `src/hooks/` and `src/lib/` hold only shared code.
- Styling: Tailwind v4 utilities via `cn()`. No CSS modules, no inline
  style objects for layout.
- File naming: every page and component file is `PascalCase.tsx` matching
  its primary export (`LibrarySwitcher.tsx`, never `library-switcher.tsx`);
  test files mirror the file under test (`LibrarySwitcher.test.tsx`).
  Hooks stay `use-kebab-case.ts`; lib and routes files stay kebab-case.
- User-facing strings live in a single module (i18n-ready)
  even while the UI is English-only.

### General
- Code organisation is ADR-075: crate boundaries (ADR-073), bounded-context
  grouping of modules, and decomposition of any module owning more than one
  responsibility (or ~1,000 non-test lines), always preserving public paths
  with re-exports so a move never churns call sites. No `utils`/`helpers`/
  `common` modules.
- No `unsafe` without a comment justifying it and a linked issue. Trivial,
  stateless FFI reads (e.g. a single `libc::statvfs`/`statfs` call) are
exempt from the *linked issue* requirement when the `// SAFETY:` comment
fully justifies the call (amended 2026-08-17).
- No `unwrap()` / `expect()` outside tests. This is enforced by clippy
  (`unwrap_used` / `expect_used` denied workspace-wide; `clippy.toml`
  allows them in `#[cfg(test)]`).
No `.clone()`-to-satisfy-the-borrow-checker without a comment. Try
  references/lifetimes first.
- Exception to the clone rule: entity id newtypes (ADR-030) wrap `String`
  and are deliberately non-`Copy`, a `.clone()` on an id is required by
the type, not lazy borrowing, and needs no comment.

## Anti-fabrication rule
Never invent a value (API shape, ffmpeg flag, metadata provider field, HTTP
header, CLI flag) and present it as verified.
- Can't find it in real source/docs? Write
  `// NOT FOUND; needs human confirmation` and stop, or ask.
- When copying an external API shape (TMDb, TVDb, MusicBrainz, DeepSeek),
  cite the exact doc page it came from.

## How to verify your work
Run `bash scripts/verify.sh` after every change. It detects which packages
are touched (ADR-032), runs the relevant gates in parallel, and every gate
is independently runnable from `scripts/verify/`. The gates are:

- Rust changes (`crates/`, `migrations/`, …) → cargo check/fmt/clippy/test
  (`test` = nextest when installed, `cargo test` fallback)
- Web changes (`web/`) → pnpm typecheck/lint/audit/test/build
- API-surface changes (`crates/api/`, `openapi/`) → cargo gates +
  `openapi-drift` + `openapi-breaking` + web typecheck/lint. Regenerate BEFORE
  verifying (`bash bin/gen-openapi.sh && cd web && pnpm run codegen`), ADR-031
- Coverage (`--all` / CI) → rust-coverage + web-coverage (these run the tests; the plain test gates are scoped/local)
- Scheduled, non-gating depth → Miri + criterion workflows (never PR-blocking; `docs/testing.md`)
- Docs/infra-only changes → ADR guards only

`bash scripts/verify.sh --all` runs the full gate (release, or a change
spanning both packages). Do not mark a task done until the applicable
gates pass.

### ADR format and enforcement

Every ADR has YAML front-matter (`id`, `title`, `status`, `area`, `date`,
`enforced_by`) and a `## Rule` / `## Enforcement` body. `enforced_by` points
at a real gate (an executable `scripts/adr/guards/adr-NNN.sh` or a test
file). There are no placeholder guards: a rule that cannot be mechanically
checked must be marked `status: policy` with `enforced_by: []` and an explicit
note in `## Enforcement`. Policy ADRs are binding but reviewed, not CI-gated.

- Check: `python3 scripts/adr/adr.py check`
- Regenerate the index: `python3 scripts/adr/adr.py index --write`
- Run all guards: `bash scripts/adr/run-guards.sh`
- Template: `.agents/decisions/_TEMPLATE.md`
- Dependency changes: register the crate in `scripts/adr/rust-deps.txt` or
  `scripts/adr/web-deps.txt` (ADR-062 guard).
- FK cascades: register the `table.column` in
  `scripts/adr/cascade-allowlist.txt` (ADR-074 guard).
- Modules over ~1,000 non-test lines: they must be in
  `scripts/adr/module-size-allowlist.txt` as a refactor target (ADR-075 guard);
  new offenders fail.

## After completing a task
- If you keep a local `.agents/context.md`, update it. The tracked record is
  the project tracker and the ADR index.
- Close the issue in the project tracker when the work is done.
- If you added/changed an ADR: run
  `python3 scripts/adr/adr.py index --write` and make sure its guard passes
  (`bash scripts/adr/run-guards.sh`).
- Sync the documentation for the scope your task touched:
  - Backend (`Scope: backend` / `mixed`): `mariner.toml.example` for new
    config fields, `docs/architecture.md` for schema/flow changes (ADR-012
    checklist), `docs/benchmarks.md` for new performance data, and
    `docs/packaging.md` for release changes
  - Frontend (`Scope: frontend` / `mixed`): regenerated client when the
    API surface changed (ADR-031), `docs/architecture.md` for
    static-serving behavior changes
  - User-facing feature or behavior changes (either scope): update the
    `mariner-docs` repository, not `docs/` or `README.md`

### Config-field checklist (anti-drift)

When adding or changing a config field:

1. **TOML placement** -- In `mariner.toml.example`, top-level fields
   (`libraries`, `log_level`, …)
   MUST appear **before** the first `[section]` header. Provider keys
   belong in the `[providers]` section. Fields that belong
   in a section (`[server]`, `[database]`, …) MUST go inside it. Naming
   the wrong section or nesting a top-level key under a section causes
   serde to silently drop it.
2. **Env-var cleanup list** -- In `crates/core/src/config/tests.rs`, the
   `MARINER_ENV_VARS` constant (used by `with_clean_env` / `with_env_var`
   to save/restore state in parallel tests) MUST include every env var
   that `apply_env_overrides()` reads. Adding a `std::env::var("MARINER_…")`
   call there without adding a matching entry to `MARINER_ENV_VARS` will
   cause test pollution (env var bleeds between tests).
3. **Test coverage** -- The test `test_example_toml_structure` in
   `config/tests.rs` must be updated or extended to cover the new field. This
   proves the field lands in the correct struct field through the TOML
   parser, not just through env-var override. If both a top-level and
   a nested-section path exist for the same field (impossible in the
   current schema; don't introduce it), test each path explicitly.
