# Mariner — Agent Instructions

## Repo structure
```
crates/
  core/         — scanning, metadata providers, library domain model
                  (runtime-agnostic where possible, no HTTP)
  api/          — Axum HTTP layer: streaming endpoints, OpenAPI spec
  mariner/      — the binary crate; wires core + api into one executable
migrations/     — sqlx migrations (SQLite schema)
docs/
  benchmarks.md — scan-speed / idle-RAM results vs Jellyfin, updated per ADR-009
.agent/
  context.md    — living codebase state, updated after every task
  decisions.md  — architecture decisions (ADRs), read before every task
  tasks.md      — task queue, the only file you update day-to-day
scripts/
  run.sh        — pre-flight automation + hands off to the agent
  verify.sh     — post-task verification gate
  critic.sh     — DeepSeek-driven convention reviewer
.zed/
  settings.json — Agent Panel provider config (DeepSeek), no secrets committed
LICENSE-MIT
LICENSE-APACHE
```

## Toolchain
Cargo only, stable Rust channel. No pnpm/npm-equivalent confusion here —
just don't reach for nightly features without an ADR justifying it.
- Build: `cargo build --workspace`
- Test: `cargo test --workspace`
- Format: `cargo fmt --all`
- Lint: `cargo clippy --workspace --all-targets -- -D warnings`

## Agent / model
Zed Agent Panel, configured against DeepSeek via an OpenAI-compatible
endpoint (see `.zed/settings.json`) — not Codex CLI, not Claude Code.
Default model: `deepseek-v4-flash` for routine tasks. Reserve
`deepseek-v4-pro` for anything genuinely architecturally tricky (streaming
protocol design, the transcoding pipeline, subtitle sync logic).

## Working with Zed + DeepSeek — read this before assuming full automation
As of this writing, Zed does not have a stable, publicly documented way to
drive the built-in Agent Panel fully headlessly on a per-task basis, the
way `codex exec` or `claude -p` do. Zed's headless mode is built for
remote-SSH development and internal eval tooling, not general task
automation. Practically:
- `scripts/run.sh` automates everything that doesn't require the agent
  (pull, build, pre-flight check, surface the active task) and then hands
  off — you paste the active task into the Agent Panel yourself.
- If Zed ships a public headless agent CLI later, update this section and
  `run.sh` accordingly — check zed.dev/docs, don't assume this has changed.

## Before writing any code
1. Read `.agent/context.md` — current codebase state
2. Read `.agent/decisions.md` — architecture decisions, follow without exception
3. Read `.agent/tasks.md` — identify the first pending task under `## Active`
4. For any API/streaming/metadata task, check `docs/` for existing notes
   before inventing a protocol or provider shape

## Conventions — non-negotiable

### Core (crates/core)
- Runtime-agnostic where possible — no `tokio` types leaking into public
  signatures unless genuinely required.
- Errors: `thiserror`-derived enums per module. No `anyhow` in `core`.
- No `unwrap()`/`expect()` outside `#[cfg(test)]` code.
- Every metadata provider (TMDb, TVDb, MusicBrainz, ...) implements one
  common provider trait. New providers are additive — never special-case
  one provider's response shape into shared scan/library logic.

### API (crates/api)
- Axum only. No Actix, no Rocket, no raw hyper server setup.
- `anyhow` is allowed at this boundary, converted to proper HTTP error
  responses — never leaked as a raw 500 with a debug string.
- Streaming/range-request handling goes through tower middleware, not
  hand-rolled per-endpoint.

### Database
- SQLite via `sqlx`, compile-time checked queries (`sqlx::query!`) for
  anything static. No Diesel, no SeaORM.
- Migrations live in `migrations/`, applied via `sqlx migrate` on startup.

### General
- No `unsafe` without a comment justifying it and a linked issue.
- No `.clone()`-to-satisfy-the-borrow-checker without a comment — try
  references/lifetimes first.

## Anti-fabrication rule
Never invent a value (API shape, ffmpeg flag, metadata provider field, HTTP
header, Zed CLI flag) and present it as verified.
- Can't find it in real source/docs? Write
  `// NOT FOUND — needs human confirmation` and stop, or ask.
- When copying an external API shape (TMDb, TVDb, MusicBrainz, DeepSeek),
  cite the exact doc page it came from.

## How to verify your work
Run `bash scripts/verify.sh` after every change. Do not mark a task done
until it passes.

## After completing a task
- Update `.agent/context.md` with current state (terse, no bloat)
- Mark the task done in `.agent/tasks.md`
- Run `bash scripts/critic.sh` for a second opinion before committing
