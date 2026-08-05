# Mariner -- Agent Instructions

## Repo structure
```
crates/
  core/         -- scanning, metadata providers, library domain model
                  (runtime-agnostic where possible, no HTTP)
  api/          -- Axum HTTP layer: streaming endpoints, OpenAPI spec
  mariner/      -- the binary crate; wires core + api into one executable
  mariner-bench/  benchmark harness for scanner throughput (ADR-009)
web/            -- React SPA (MAR-074, ADR-031): Vite + TypeScript + Tailwind;
                  built to web/dist, served by the binary at /
bin/
  gen-openapi.sh  -- regenerates openapi/spec.json from the binary (ADR-028/031)
openapi/
  spec.json       -- checked-in OpenAPI spec, source for the web API client
migrations/     -- sqlx migrations (SQLite schema)
docs/
  README.md        -- doc index (map by reader role -- run it / build a client / contribute)
  architecture.md  -- system's stable shape: crates, schema, flows, config, errors, repos
  deployment.md    -- Docker + single-binary distribution paths, ffmpeg decision
  remote-access.md -- TLS, reverse proxies, Cloudflare Tunnel
  benchmarks.md    -- scan-speed / idle-RAM results vs Jellyfin, updated per ADR-009
  api-getting-started.md -- client-facing API guide
  features/        -- feature deep-dives (parental-controls, guest-sharing, ...)
  plans/           -- active plans; shipped plans go to plans/archive/
.agents/
  context.md    -- living codebase state, updated after every task
  decisions.md  -- architecture decisions (ADRs), read before every task
  tasks.md      -- task queue, the only file you update day-to-day
  skills/       -- reusable agent skills (e.g. quality-review)
scripts/
  run.sh        -- pre-flight automation + hands off to the agent
  verify.sh     -- post-task verification gate
LICENSE-MIT
LICENSE-APACHE
```

## Toolchain
Stable Rust channel for the Rust workspace (`crates/`). Cargo only there —
no JS tooling inside the Rust crates. The web UI (`web/`, MAR-074 / ADR-031)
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

`scripts/verify.sh` gates both packages: the four cargo checks plus web
typecheck + lint + test + build.

## Before writing any code
1. Read `.agents/context.md` -- current codebase state
2. Read `.agents/decisions.md` -- architecture decisions, follow without exception
3. Read `.agents/tasks.md` -- identify the first pending task under `## Active`
4. For any API/streaming/metadata task, check `docs/` for existing notes
   before inventing a protocol or provider shape
5. Read `docs/architecture.md` if your task touches schema, scanning,
   providers, error mapping, config, or data flow -- it describes the
   current state you're building on
6. Check `mariner.toml.example` when adding new config fields -- the example
   must reflect every field the `Config` struct supports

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

### General
- No `unsafe` without a comment justifying it and a linked issue.
No `.clone()`-to-satisfy-the-borrow-checker without a comment. Try
  references/lifetimes first.
- Exception to the clone rule: entity id newtypes (ADR-030) wrap `String`
  and are deliberately non-`Copy` — a `.clone()` on an id is required by
the type, not lazy borrowing, and needs no comment.

## Anti-fabrication rule
Never invent a value (API shape, ffmpeg flag, metadata provider field, HTTP
header, CLI flag) and present it as verified.
- Can't find it in real source/docs? Write
  `// NOT FOUND; needs human confirmation` and stop, or ask.
- When copying an external API shape (TMDb, TVDb, MusicBrainz, DeepSeek),
  cite the exact doc page it came from.

## How to verify your work
Run `bash scripts/verify.sh` after every change. Do not mark a task done
until it passes.

## After completing a task
- Update `.agents/context.md` with current state (terse, no bloat)
- Mark the task done in `.agents/tasks.md`
- Sync all related documentation: `mariner.toml.example` for any new config
  fields, `docs/architecture.md` for any architecture-affecting change
  (see ADR-012 for the full checklist), `docs/benchmarks.md` for new
  performance data, `README.md` for any user-facing feature changes

### Config-field checklist (anti-drift)

When adding or changing a config field:

1. **TOML placement** -- In `mariner.toml.example`, top-level fields
   (`libraries`, `log_level`, …)
   MUST appear **before** the first `[section]` header. Provider keys
   belong in the `[providers]` section (see MAR-037). Fields that belong
   in a section (`[server]`, `[database]`, …) MUST go inside it. Naming
   the wrong section or nesting a top-level key under a section causes
   serde to silently drop it.
2. **Env-var cleanup list** -- In `crates/core/src/config.rs`, the
   `MARINER_ENV_VARS` constant (used by `with_clean_env` / `with_env_var`
   to save/restore state in parallel tests) MUST include every env var
   that `apply_env_overrides()` reads. Adding a `std::env::var("MARINER_…")`
   call there without adding a matching entry to `MARINER_ENV_VARS` will
   cause test pollution (env var bleeds between tests).
3. **Test coverage** -- The test `test_example_toml_structure` in
   `config.rs` must be updated or extended to cover the new field. This
   proves the field lands in the correct struct field through the TOML
   parser, not just through env-var override. If both a top-level and
   a nested-section path exist for the same field (impossible in the
   current schema; don't introduce it), test each path explicitly.
