# Codebase Context

Last updated: 2026-07-26 (post-review MAR-004: symlink-to-dir fix, consistent mtime error handling, spawn_blocking note)

## Current state
Cargo workspace with three member crates bootstrapped:

```
crates/core/      — package `mariner-core`, config system (MAR-002), domain models (MAR-003)
crates/api/       — lib crate, stub only (axum + tokio deps added)
crates/mariner/   — binary crate, opens SQLite DB and applies migrations on startup
```

## Recent improvements (post-commit review)

### Schema changes (`migrations/20260725000001_initial_schema.sql`)
- **`UNIQUE(name)` on `libraries`**: Library names are now unique — they serve as
  the human-facing identifier and `find_by_name` is guaranteed single-row.
- **`updated_at` on `metadata_overrides`**: The table now tracks when an override
  was last modified, matching the convention of all other tables.

### Model code changes
- **`RETURNING *` on all inserts**: Every `insert` function now uses SQLite's
  `RETURNING` clause instead of doing an INSERT + SELECT round-trip. This is
  both faster and safer (no reliance on secondary uniqueness).
- **No production `unwrap()` calls**: `SystemTime::now().duration_since(UNIX_EPOCH)`
  now uses `map_err` → `ModelError::DatabaseError` in all update functions
  (previously violated ADR-006).
- **`media_metadata::update` now takes `&UpdateMediaMetadata` struct**: Replaced
  the 7-positional-parameter signature, removing the `#[allow(clippy::too_many_arguments)]`.
  `UpdateMediaMetadata` is re-exported from `models/mod.rs`.
- **Shared test helper `test_support::now_secs()`**: Eliminates the duplicate
  `fn now()` in every model test module.

### New tests
- `insert_duplicate_name_is_rejected` — validates `UNIQUE(name)` on libraries
- `same_path_different_libraries_dont_conflict` — validates cross-library path isolation
- `update_partial_fields_preserve_unchanged_values` — proves that updating only
  the title on `media_metadata` leaves all other fields intact

Root files: `Cargo.toml` (workspace), `.gitignore`, `rust-toolchain.toml`,
`LICENSE-MIT`, `LICENSE-APACHE`, `README.md`.

Migrations directory: `migrations/` at workspace root (sqlx convention).

## Configuration system (`crates/core/src/config.rs`)

Three-layer precedence (later overrides earlier):
1. **Built-in defaults** — hardcoded `Default` impls
2. **TOML config file** — optional `mariner.toml` in CWD, or explicit path
3. **Environment variables** — prefixed `MARINER_`, double-underscore (`__`)
   separates nested keys (e.g. `MARINER_SERVER__PORT`)

### Config struct covers:
- **Server** — bind address (default `127.0.0.1`) and port (default `7797`)
- **Libraries** — `Vec<PathBuf>`, empty by default; semicolon-separated via env var
- **Database** — path (default `./data/mariner.db`)
- **Log level** — enum `LogLevel` (default `Info`)

### `Config::load(path: Option<&Path>) -> Result<Config, ConfigError>`
- `Some(path)` — file must exist or returns `ConfigError::FileNotFound`
- `None` — tries `mariner.toml` silently; absent file is not an error
- TOML parse errors return `ConfigError::ParseError` with a descriptive message
- Invalid env var values return `ConfigError::InvalidEnvVar` — never panics

### Error type: `ConfigError`
- Uses `#[derive(thiserror::Error)]` with `#[error(...)]` format strings

## Domain models — repository pattern (`crates/core/src/models/`)

Per **ADR-014**, each module owns both the struct *and* every typed async function
that touches that table. Callers (tests, scanner, API handlers) use repository
functions; they never write SQL directly.

### `library.rs`
- `Library` struct — `id`, `name`, `type` (LibraryType), timestamps
- `LibraryType` enum — Movie, Tv, Music, Other; implements `sqlx::Type`+`Decode` for DB round-trips
- `NewLibrary` — insert payload
- Repository functions: `insert`, `find_by_id`, `find_by_name`, `count`, `delete`
- **Test module co-located** — `insert_and_query_library`, `count_returns_zero_on_empty_database`, `delete_library_with_media_items_fails`

### `media_item.rs`
- `MediaItem` struct — `id`, `library_id`, `path`, `size`, `mtime`, timestamps
- `MediaItemWithLibrary` — flat JOIN result with library name and type
- `NewMediaItem` — insert payload
- Repository functions: `insert`, `find_by_id`, `find_with_library_by_id`
- **Test module co-located** — `insert_media_item_linked_to_library`, `duplicate_library_id_path_is_rejected`, `nonexistent_library_id_is_rejected`

### `media_metadata.rs`
- `MediaMetadata` struct — one row per media item (provider-sourced values): `title`, `year`, `runtime`, `overview`, `poster_url`, `provider`
- `NewMediaMetadata` — insert payload
- Repository functions: `insert`, `find_by_media_item_id`
- **Test module co-located** — `insert_and_find_metadata_by_media_item_id`

### `metadata_override.rs`
- `MetadataOverride` struct — manual edits layered on provider values: `media_item_id`, `field_name`, `override_value`, `created_at`
- `NewMetadataOverride` — insert payload
- Repository functions: `insert`, `find_by_media_item_id`, `find_by_media_item_id_and_field`, `update`, `delete`
  - `update` returns `MetadataOverrideNotFound` if no row matches the `media_item_id` + `field_name`
  - `delete` is idempotent — always returns `Ok(())`
- **Test module co-located** — covers insert, duplicate-UNIQUE rejection, empty find, field-specific find (happy + nonexistent), update (happy + nonexistent), delete (happy + nonexistent/idempotent)

### `user.rs`
- `User` struct — `username`, `password_hash` (opaque PHC string), `display_name`, `is_admin`, timestamps
- `NewUser` — insert payload
- Repository functions: `insert`, `find_by_username`, `find_by_id`
- **Test module co-located** — `insert_user_round_trips_correctly`

### Error type (`error.rs`)
- `ModelError` — `thiserror` enum with per-entity NotFound variants + InvalidLibraryType + DatabaseError

## Scanner engine (`crates/core/src/scanner.rs`)

MAR-004: First-scan-only filesystem scanner. Walks a library's root path
recursively, filters by extension per library type, and inserts new files
into `media_items`.

### Extension lists (hardcoded, per library type)
- **Movie / Tv**: `mp4`, `mkv`, `avi`, `mov`, `wmv`, `flv`, `webm`, `m4v`
- **Music**: `mp3`, `flac`, `wav`, `aac`, `ogg`, `wma`, `m4a`, `opus`
- **Other**: empty (no automatic matching)

### Entry point
- `scan_library(library: &Library, root_path: &Path, pool: &SqlitePool) -> Result<ScanReport, ScanError>`
  - Validates the root path exists and is a directory
  - Preloads all known paths for the library via `media_item::find_paths_by_library_id()`
    (one bulk SELECT instead of N per-file DB lookups)
  - Internally split: `walk_directory` (iterative DFS), `handle_entry` (dotfile
    check, symlink-aware dir detection), `handle_file` (extension check,
    metadata read, DB insert)
  - Follows symlinks to directories (`path.is_dir()` follows symlinks, unlike
    `DirEntry::file_type().is_dir()`)
  - Tracks canonicalised paths to detect symlink loops
  - Per-file issues accumulate into `ScanReport.issues` (`Vec<ScanIssue>`);
    single failures do not abort

### Known limitation (pre-MAR-013)
- All filesystem calls (canonicalize, read_dir, metadata) are sync inside
  async fn. A `TODO(MAR-013)` comment in `scan_library` marks this for
  wrapping in `tokio::task::spawn_blocking` before the Axum server goes live.

### Explicitly NOT done (deferred to MAR-005)
- Change detection for already-known files (size/mtime comparison)
- Any deletion or "missing file" handling
- Metadata fetching

### ScanReport / ScanIssue
- `files_found`: total matching files on disk
- `files_inserted`: newly inserted rows
- `files_skipped`: already in DB (or duplicate caught by UNIQUE constraint)
- `issues: Vec<ScanIssue>` — structured per-entry issue: `path` + `message`

### Tests
- Extension filtering for movie, music, and other library types
- Hidden files/directories are skipped
- Second scan does not insert duplicates
- Unreadable directory is recorded as an error; rest of scan completes
- Two libraries scanning the same directory don't cross-contaminate
- Nonexistent root path and file-as-root-path return `InvalidLibraryPath`
- Symlink loop does not cause infinite loop
- Symlink-to-directory is traversed (NAS-mount pattern)

`tempfile` added as core dev-dependency for temporary directory fixtures.

Integration test (`models/mod.rs` — `integration_tests`)
- `metadata_override_does_not_destroy_provider_values` — cross-table contract test
  (proves original provider values survive an override)

## Shared test support (`crates/core/src/test_support.rs`)

`#[cfg(test)] pub mod test_support` — provides `test_pool() -> SqlitePool`:
- In-memory SQLite with migrations applied
- Used by every model-file test module to avoid boilerplate duplication
- Requires `sqlx`'s `migrate` + `macros` features in core's `[dev-dependencies]` only
  (never leaks into production builds)

## Database lifecycle (`crates/mariner/src/db.rs`)

- `init_pool(path: &Path) -> Result<SqlitePool, DbError>` — creates parent dirs if needed,
  opens SQLite file, runs pending migrations, returns pool
- `init_test_pool() -> Result<SqlitePool, DbError>` (test-only) — in-memory SQLite for testing
- `DbError` enum: `PoolError`, `MigrationError`
- Tests are **lifecycle-only**: migration application, directory creation, re-init idempotency
  (all verified **through repository functions** per ADR-014, not inline SQL)
- Uses `tempfile` crate (dev-dependency) for filesystem-level lifecycle tests

### Migration (`migrations/20260725000001_initial_schema.sql`)

Tables: `libraries`, `media_items`, `media_metadata`, `metadata_overrides`, `users`

Key design decisions locked in:
- **Foreign keys use `ON DELETE RESTRICT`** — deleting a library with items fails loudly
  (no silent cascade; ADR-011). Applies to all FK relationships in this schema.
- **Metadata overrides are additive, not destructive.** Provider values live in
  `media_metadata`. Manual edits go into `metadata_overrides` (field_name + value).
  The original provider values are always retrievable.
- **Password hashes: Argon2id, PHC format.** Stored in a single `password_hash` column
  as an opaque string. Actual hashing logic is MAR-025.
- **Timestamps: Unix epoch seconds, stored as `INTEGER`.** Applies to all `created_at`
  and `updated_at` columns, plus `media_items.mtime`.
- **Uniqueness constraint: `UNIQUE(library_id, path)` on `media_items`** — guards
  against scanner bugs inserting duplicate rows.

### sqlx dependency — workspace inheritance

`sqlx` version and base features declared once in `[workspace.dependencies]` at root
`Cargo.toml` (per Cargo workspace dep convention, decided after MAR-003-1):

```toml
[workspace.dependencies]
sqlx = { version = "0.9", default-features = false, features = ["runtime-tokio", "sqlite", "derive"] }
```

| Crate | How it references sqlx | Additional features |
|---|---|---|
| `crates/core` `[dependencies]` | `sqlx.workspace = true` | (inherits base only) |
| `crates/core` `[dev-dependencies]` | `sqlx = { workspace = true, features = ["migrate", "macros"] }` | `migrate`, `macros` (test only) |
| `crates/mariner` `[dependencies]` | `sqlx = { workspace = true, features = ["migrate", "macros"] }` | `migrate`, `macros` |

`migrate` never enters the production build through `mariner-core`. Verified via
`cargo tree -p mariner -e features | grep migrate`.

No TLS features required (SQLite is local-file, not network).

### Other key dev-dependencies
- `tokio` (mariner): `rt`, `macros`, `fs`
- `tokio` (core, dev): `rt`, `macros`
- `tempfile` (mariner, dev): lifecycle test temp directories

## Known environment facts
- Language/toolchain: Rust, stable channel (pinned via `rust-toolchain.toml`)
- Verified: `cargo build --workspace`, `cargo check --workspace`, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all pass
- Binary `mariner` loads config, opens SQLite DB, applies migrations, prints "Database ready"
- Web framework: Axum (ADR-002)
- Database: SQLite via sqlx — migrations in `migrations/` (ADR-003, MAR-003)
  - Pool created in `crates/mariner/src/db.rs`, called from `main.rs`
- Error handling: `thiserror` in core (ConfigError, ModelError, DbError), `anyhow` at
  the api/mariner boundary (ADR-006)
- Licensing: dual MIT / Apache-2.0 (ADR-007)
- Metadata providers: pluggable trait in core (ADR-005)
- Agent: Zed Agent Panel, DeepSeek provider (ADR-010)

## Known issues / gotchas
- **Crate name collision — do not name a crate `core`**: The `config` module in
  MAR-002 was originally in a crate named `core`. When `rustdoc` compiles
  doctests, it injects the crate into scope under its package name — so a crate
  named `core` shadows the real `::core` standard-library crate. Any macro that
  generates absolute paths like `::core::fmt::...` (e.g. `thiserror::Error`,
  `serde::Deserialize` in some configurations) breaks with spurious
  "cannot find ... in `core`" errors. Fixed by renaming the package to
  `mariner-core`.
  Watch for this in any future crate: avoid package names that collide with
  Rust's prelude or std crates (`std`, `core`, `alloc`, `proc_macro`, `test`).
- **Parallel test env-var pollution**: Tests that set `MARINER_` env vars use
  a global `Mutex` (`ENV_LOCK`) to serialise access, since `std::env::set_var`
  is documented as unsafe in multi-threaded contexts.
- **Migration path**: `sqlx::migrate::Migrator::new()` resolves paths relative
  to `CARGO_MANIFEST_DIR` at compile time. The mariner crate is at `crates/mariner/`,
  so migration paths traverse up two levels to the workspace root then into
  `migrations/`. This is handled in `db.rs` but must be replicated if another
  crate needs to run migrations directly.
- **sqlx::FromRow + custom enums**: Custom enums stored as TEXT (like `LibraryType`)
  need manual `sqlx::Type` and `sqlx::Decode` implementations to bridge the enum
  to/from the DB string. See `library.rs` for the pattern.
