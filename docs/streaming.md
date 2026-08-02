# MAR-027: Direct Play Streaming — Implementation Plan

Last updated: 2026-08-02

---

## 1. Overview

Implement `GET /api/v1/items/{id}/stream` — serve raw media file bytes with full
HTTP `Range` (RFC 7233) support for seeking. No transcoding, no capability
negotiation. This is the baseline: direct play only.

The streaming endpoint creates a playback session — a `playback_state` row at
position=0 — that MAR-025's player-driven position updates (`PUT
/items/{id}/playback-state`) subsequently update.

---

## 2. Architecture

```
┌──────────────────────────────────────────────────────────────┐
│  api/routes/stream.rs                                         │
│  GET | HEAD /api/v1/items/{id}/stream                         │
│                                                               │
│  1. Extract ItemId + Range header from request                │
│  2. Call StreamService::resolve_metadata(item_id)              │
│     → validates item exists, not missing, resolves MIME       │
│  3. Open file (tokio::fs::File) → map NotFound to 404         │
│  4. Get real file size from file.metadata() (never DB size)   │
│  5. Call PlaybackService::start_session(owner_id, item_id)    │
│     → creates/upserts playback_state row at position=0        │
│  6. Publish StreamStarted domain event (ADR-025)              │
│  7. Call StreamService::parse_range(header, real_size)        │
│  8. Build 200/206/416 response with proper headers + body     │
└──────────────┬───────────────────────────────────────────────┘
               │
┌──────────────▼───────────────────────────────────────────────┐
│  core/services/stream.rs  —  StreamService (ADR-027)          │
│                                                               │
│  resolve_metadata(item_id) → StreamMetadata                   │
│    ├─ media_item::find_by_id       (check missing_since=NULL) │
│    └─ technical_info::find_optional (content-type / duration) │
│                                                               │
│  resolve_content_type(container, path) → String (pure)        │
│    ├─ extension-based mapping (PRIMARY — most precise)        │
│    ├─ probe container mapping (FALLBACK)                      │
│    └─ application/octet-stream    (LAST RESORT)               │
│                                                               │
│  parse_range(header, file_size) → ParseRangeResult (pure)     │
│    ├─ None → Full                                             │
│    ├─ bytes=N-M → Partial (clamped to file_size-1)            │
│    ├─ bytes=N-  → Partial (open-ended, to EOF)                │
│    ├─ bytes=-N  → Partial (suffix range)                      │
│    ├─ N ≥ size  → Unsatisfiable (416)                         │
│    └─ Multiple ranges → first only (v1)                       │
└──────────────────────────────────────────────────────────────┘
```

### Layer responsibilities

| Layer | Owns | Does NOT own |
|---|---|---|
| `StreamService` (core) | DB lookups, content-type resolution, range parsing, missing_since check | File I/O, HTTP headers, response body construction |
| Handler (api) | File I/O, session creation (via PlaybackService), event publishing, HTTP response | Business rules, range arithmetic, content-type mapping |

---

## 3. New Types

### 3.1 `StreamMetadata` (core/services/stream.rs)

```rust
/// Resolved metadata for a stream request — the handler opens the file from this.
#[derive(Debug, Clone)]
pub struct StreamMetadata {
    /// Absolute path to the media file on disk (from media_item.path).
    pub file_path: String,
    /// Resolved MIME type (extension-first, probe-fallback, octet-stream last).
    pub content_type: String,
    /// Duration in seconds from probed technical info, or 0.0 if not probed.
    pub duration_seconds: f64,
}
```

### 3.2 `ByteRange` (core/services/stream.rs)

```rust
/// A parsed byte range — start and end are both inclusive and 0-indexed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    /// Inclusive end byte position (clamped to `file_size - 1`).
    pub end: u64,
}
```

### 3.3 `ParseRangeResult` (core/services/stream.rs)

```rust
/// Outcome of parsing an HTTP Range header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseRangeResult {
    /// No Range header — serve the full file (200).
    Full,
    /// Valid range — serve partial content (206).
    Partial(ByteRange),
    /// Range is syntactically valid but unsatisfiable (e.g., start ≥ file_size).
    Unsatisfiable,
}
```

### 3.4 `StreamError` (core/services/stream.rs)

```rust
/// Errors specific to the streaming capability.
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum StreamError {
    #[error("media item not found: {0}")]
    ItemNotFound(String),

    #[error("file is marked missing (scanner removed it): {0}")]
    FileMissing(String),

    #[error("database error: {0}")]
    DatabaseError(String),
}
```

### 3.5 `StreamStarted` domain event (core/events.rs)

```rust
/// Published when a client starts streaming a media item (MAR-027).
#[derive(Debug, Clone)]
pub struct StreamStarted {
    pub user_id: UserId,
    pub item_id: ItemId,
    /// Always 0.0 on stream start — the player updates this later.
    pub position_seconds: f64,
}
```

---

## 4. Content-Type Resolution

### Priority order

1. **File extension** (most precise — disambiguates `"mov,mp4,m4a,3gp,3g2,mj2"` container family)
2. **Probe container** (ffprobe `format_name` primary entry — fallback)
3. **`application/octet-stream`** (last resort)

### Extension → MIME mapping

Mirrors the scanner's hardcoded extension lists for exhaustive coverage:

**Video extensions** (from `scanner/walker.rs` `VIDEO_EXTENSIONS`):
| Extension | MIME type |
|---|---|
| `.mp4` | `video/mp4` |
| `.mkv` | `video/x-matroska` |
| `.avi` | `video/x-msvideo` |
| `.mov` | `video/quicktime` |
| `.wmv` | `video/x-ms-asf` |
| `.flv` | `video/x-flv` |
| `.webm` | `video/webm` |
| `.m4v` | `video/mp4` |

**Additional video extensions** (from context.md scanner list, broader than `VIDEO_EXTENSIONS`):
| Extension | MIME type |
|---|---|
| `.mpg`, `.mpeg` | `video/mpeg` |
| `.ts` | `video/mp2t` |
| `.m2ts` | `video/mp2t` |
| `.iso` | `application/x-iso9660-image` |
| `.ogv` | `video/ogg` |

**Audio extensions** (from `scanner/walker.rs` `AUDIO_EXTENSIONS`):
| Extension | MIME type |
|---|---|
| `.mp3` | `audio/mpeg` |
| `.flac` | `audio/flac` |
| `.wav` | `audio/wav` |
| `.aac` | `audio/aac` |
| `.ogg` | `audio/ogg` |
| `.wma` | `audio/x-ms-wma` |
| `.m4a` | `audio/mp4` |
| `.opus` | `audio/opus` |

**Additional audio extensions** (from context.md scanner list):
| Extension | MIME type |
|---|---|
| `.aiff` | `audio/aiff` |
| `.dsf` | `audio/dsf` |
| `.dff` | `audio/dff` |

### Container → MIME mapping (probe fallback)

ffprobe `format.format_name` is comma-separated (e.g. `"matroska,webm"`). We split
on comma and check each token against this map (first match wins):

| Container token | MIME type |
|---|---|
| `matroska` | `video/x-matroska` |
| `webm` | `video/webm` |
| `mov` | `video/quicktime` |
| `mp4` | `video/mp4` |
| `m4a` | `audio/mp4` |
| `avi` | `video/x-msvideo` |
| `asf` | `video/x-ms-asf` |
| `wmv` | `video/x-ms-asf` |
| `flv` | `video/x-flv` |
| `ogg` | `video/ogg` |
| `wav` | `audio/wav` |
| `mp3` | `audio/mpeg` |
| `aac` | `audio/aac` |
| `flac` | `audio/flac` |
| `opus` | `audio/opus` |
| `mpegts` | `video/mp2t` |

### Resolution function signature

```rust
/// Resolve the MIME type for a media file.
///
/// # Arguments
/// * `probe_container` — ffprobe `format.format_name` (comma-separated), or `None`
/// * `file_path` — the file path, used for extension extraction
///
/// # Resolution order
/// 1. File extension → MIME (most precise)
/// 2. Probe container tokens → MIME (fallback)
/// 3. `application/octet-stream` (last resort)
pub fn resolve_content_type(probe_container: Option<&str>, file_path: &str) -> String
```

---

## 5. Range Parsing (`StreamService::parse_range`)

### RFC 7233 compliance

| Syntax | Semantics | Implementation |
|---|---|---|
| `bytes=N-M` | Bytes from N to M inclusive | Clamp M to `file_size - 1`. If N > M after clamp → `Unsatisfiable` |
| `bytes=N-` | Bytes from N to end | End = `file_size - 1`. If N ≥ `file_size` → `Unsatisfiable` |
| `bytes=-N` | Last N bytes | Start = `file_size - N`, clamped to 0. End = `file_size - 1`. If file_size=0 → `Unsatisfiable` |
| `bytes=A-B, C-D` | Multiple ranges | Take first range only (v1 scope) |
| No header | Full file | `Full` |
| Invalid syntax | Unparseable | `Unsatisfiable` (416) |

### Edge cases handled

| Input | File size | Result |
|---|---|---|
| `bytes=0-` | 0 | `Unsatisfiable` (no bytes to serve) |
| `bytes=-1` | 0 | `Unsatisfiable` |
| `bytes=0-0` | 1 | `Partial(ByteRange { start: 0, end: 0 })` — first/only byte |
| `bytes=0-99` | 50 | `Partial(ByteRange { start: 0, end: 49 })` — clamped |
| `bytes=50-` | 50 | `Unsatisfiable` (byte 50 is out of bounds for 50-byte file) |
| `bytes=49-` | 50 | `Partial(ByteRange { start: 49, end: 49 })` — last byte |
| `bytes=-500` | 100 | `Partial(ByteRange { start: 0, end: 99 })` — suffix exceeds size, clamp to full file |
| `bytes=100-0` | 200 | `Unsatisfiable` (start > end) |
| `bytes = 0 - 100` | 200 | `Partial(ByteRange { start: 0, end: 100 })` — whitespace trimmed |
| `bytes=0-99,200-299` | 300 | `Partial(ByteRange { start: 0, end: 99 })` — first range only |

---

## 6. Session Creation (`PlaybackService::start_session`)

### Why a separate method

`PlaybackService::update_position` has a 5% `IGNORE_FLOOR` — position=0 creates
no row. The streaming endpoint must create a session row even at position=0, so
the player can subsequently update it.

### Method signature

```rust
impl PlaybackService {
    /// Create or reset a playback session when streaming starts.
    ///
    /// Unlike `update_position`, this bypasses the IGNORE_FLOOR — the streaming
    /// endpoint creates a session row at position=0 so the player's subsequent
    /// `update_position` calls find an existing row to update.
    ///
    /// Repeated calls reset the position to 0 (upsert on the (user, item) pair).
    pub async fn start_session(
        &self,
        user_id: UserId,
        media_item_id: ItemId,
        duration_seconds: f64,
    ) -> Result<PlaybackState, ServiceError>
}
```

### Behavior

- Calls `playback_state::upsert` directly (bypassing `update_position`'s floor check)
- Position always set to 0.0
- `completed` always `false`
- `created_at` preserved on re-upsert (ON CONFLICT preserves original)
- `updated_at` set to current time

---

## 7. HTTP Response Construction

### 200 OK (full file)

```
HTTP/1.1 200 OK
Content-Type: video/mp4
Content-Length: 123456789
Accept-Ranges: bytes
Content-Disposition: inline; filename="movie.mp4"
```

Body: `axum::body::Body::from_stream(ReaderStream::new(file))`

### 206 Partial Content

```
HTTP/1.1 206 Partial Content
Content-Type: video/mp4
Content-Range: bytes 0-999/123456789
Content-Length: 1000
Accept-Ranges: bytes
Content-Disposition: inline; filename="movie.mp4"
```

Body: `axum::body::Body::from_stream(ReaderStream::new(file.take(len)))`
File is pre-seeked to `range.start` via `AsyncSeekExt::seek`.

### 416 Range Not Satisfiable

```
HTTP/1.1 416 Range Not Satisfiable
Content-Range: bytes */123456789
```

Body: empty.

### 404 Not Found

Standard JSON error body (same as all other endpoints):
```json
{"code": "not_found", "message": "media item not found: 999"}
```

---

## 8. HEAD Request Support

The handler detects `Method::HEAD` and constructs the same response as GET but
replaces the streaming body with `Body::empty()`. All headers are identical.

The file is still opened to verify it exists (step 3 in the handler flow), but
the body stream is never consumed.

---

## 9. Files to Create

| File | Purpose |
|---|---|
| `crates/core/src/services/stream.rs` | `StreamService`, `StreamMetadata`, `ByteRange`, `ParseRangeResult`, `StreamError`, content-type resolution, range parsing |
| `crates/api/src/routes/stream.rs` | `GET|HEAD /api/v1/items/{id}/stream` handler, `router()`, `#[utoipa::path]`, integration tests |

## 10. Files to Modify

| File | Changes |
|---|---|
| `crates/core/src/services/playback.rs` | Add `PlaybackService::start_session` method |
| `crates/core/src/services/mod.rs` | Add `pub mod stream;` + re-exports |
| `crates/core/src/lib.rs` | Add `StreamService`, `StreamError` to `pub use services::` |
| `crates/core/src/events.rs` | Add `StreamStarted` domain event + `impl DomainEvent` |
| `crates/api/src/lib.rs` | Add `stream_service: StreamService` to `AppState`, `FromRef` impl, constructor |
| `crates/api/src/routes/mod.rs` | Add `pub mod stream;` + `.merge(stream::router())` |
| `crates/api/src/error.rs` | Add `From<StreamError> for ApiError` mapping |
| `crates/api/Cargo.toml` | Add `tokio-util = { version = "1", features = ["io"] }` for `ReaderStream`; add `tempfile = "3"` to `[dev-dependencies]` |
| `.agents/context.md` | Router table: add streaming endpoint; note direct-play scope + MAR-028 capability-negotiation seam; update Current Gaps |
| `docs/architecture.md` | §5 Request Lifecycle: add streaming flow; §11: mark direct-play gap as closed |
| `docs/api-endpoint-roadmap.md` | Mark `GET /items/{id}/stream` as ✅ shipped |

---

## 11. Error Mapping

`From<StreamError> for ApiError`:

| `StreamError` variant | HTTP status | JSON `code` | Message detail |
|---|---|---|---|
| `ItemNotFound` | 404 | `not_found` | Full (safe — item ID) |
| `FileMissing` | 404 | `not_found` | Generic — "file is missing from disk" (path NOT leaked) |
| `DatabaseError` | 500 | `internal_server_error` | Generic only |

File-not-found on `tokio::fs::File::open` (step 3 in handler) is mapped to 404
in the handler itself — it's not a `StreamError` variant because the service
doesn't do FS I/O.

---

## 12. Test Plan

### 12.1 `StreamService` unit tests (`crates/core/src/services/stream.rs`, `#[cfg(test)]`)

Requires: `test-utils` feature + seeded in-memory SQLite pool.

| # | Test name | What it verifies |
|---|---|---|
| 1 | `resolve_metadata_returns_metadata_for_valid_item` | Seed item → correct path, content-type |
| 2 | `resolve_metadata_item_not_found` | Non-existent ItemId → `StreamError::ItemNotFound` |
| 3 | `resolve_metadata_rejects_missing_since` | Item with `missing_since = Some(...)` → `StreamError::FileMissing` |
| 4 | `resolve_content_type_extension_takes_priority` | `.mp4` + container="matroska,webm" → `video/mp4` |
| 5 | `resolve_content_type_falls_back_to_container` | `.xyz` + container="matroska,webm" → `video/x-matroska` |
| 6 | `resolve_content_type_no_container_uses_extension` | `.mp4` + container=None → `video/mp4` |
| 7 | `resolve_content_type_fallback_to_octet_stream` | `.xyz` + container=None → `application/octet-stream` |
| 8 | `resolve_content_type_audio_mp3` | `.mp3` → `audio/mpeg` |
| 9 | `resolve_content_type_audio_flac` | `.flac` → `audio/flac` |
| 10 | `resolve_content_type_video_mkv` | `.mkv` → `video/x-matroska` |
| 11 | `parse_range_no_header_returns_full` | `None` → `Full` |
| 12 | `parse_range_open_ended` | `"bytes=500-"`, 1000 → `Partial(500, 999)` |
| 13 | `parse_range_closed` | `"bytes=0-499"`, 1000 → `Partial(0, 499)` |
| 14 | `parse_range_clamps_end` | `"bytes=0-2000"`, 1000 → `Partial(0, 999)` |
| 15 | `parse_range_suffix` | `"bytes=-500"`, 1000 → `Partial(500, 999)` |
| 16 | `parse_range_suffix_exceeds_size` | `"bytes=-2000"`, 1000 → `Partial(0, 999)` |
| 17 | `parse_range_start_beyond_size` | `"bytes=1000-"`, 1000 → `Unsatisfiable` |
| 18 | `parse_range_zero_byte_file_full` | `None`, 0 → `Full` |
| 19 | `parse_range_zero_byte_file_range` | `"bytes=0-"`, 0 → `Unsatisfiable` |
| 20 | `parse_range_zero_byte_file_suffix` | `"bytes=-1"`, 0 → `Unsatisfiable` |
| 21 | `parse_range_first_byte` | `"bytes=0-0"`, 1 → `Partial(0, 0)` |
| 22 | `parse_range_start_greater_than_end` | `"bytes=100-0"`, 200 → `Unsatisfiable` |
| 23 | `parse_range_multiple_takes_first` | `"bytes=0-99,200-299"`, 500 → `Partial(0, 99)` |
| 24 | `parse_range_invalid_format` | `"bytes=abc-def"`, 1000 → `Unsatisfiable` |
| 25 | `parse_range_whitespace` | `"bytes = 0 - 100"`, 200 → `Partial(0, 100)` |

### 12.2 `PlaybackService::start_session` tests (`crates/core/src/services/playback.rs`)

| # | Test name | What it verifies |
|---|---|---|
| 26 | `start_session_creates_row_at_position_zero` | Row exists with position_seconds=0, completed=false |
| 27 | `start_session_is_idempotent` | Call twice → same row, created_at preserved, position reset to 0 |

### 12.3 Stream handler integration tests (`crates/api/src/routes/stream.rs`, `#[cfg(test)]`)

Requires: `test-utils` feature, `tempfile::TempDir` for real files on disk.

| # | Test name | What it verifies |
|---|---|---|
| 28 | `full_file_200_with_content_length` | 1024-byte file → 200, `Content-Length: 1024` |
| 29 | `range_206_with_content_range` | `Range: bytes=0-511` on 1024-byte file → 206, `Content-Range: bytes 0-511/1024` |
| 30 | `open_ended_range_206` | `Range: bytes=512-` → 206, correct remaining bytes |
| 31 | `suffix_range_206` | `Range: bytes=-256` on 1024-byte file → 206, `Content-Range: bytes 768-1023/1024` |
| 32 | `out_of_bounds_range_416` | `Range: bytes=2000-` on 1024-byte file → 416 |
| 33 | `missing_item_404` | Non-existent item_id → 404 JSON error |
| 34 | `stream_creates_playback_session` | Stream request → `playback_state` row exists, position=0 |
| 35 | `head_request_returns_headers_no_body` | HEAD → 200, headers present, body empty |
| 36 | `content_type_from_probe` | Item with container probe → correct MIME |
| 37 | `content_type_fallback_to_extension` | Item without probe → extension-based MIME |
| 38 | `range_first_byte` | `Range: bytes=0-0` → 206, 1 byte body |
| 39 | `range_last_byte` | `Range: bytes=1023-1023` on 1024-byte file → 206, 1 byte body |
| 40 | `accept_ranges_header_present` | Any 200/206 response includes `Accept-Ranges: bytes` |
| 41 | `content_disposition_inline` | Response includes `Content-Disposition: inline; filename="..."` |
| 42 | `empty_file_200` | 0-byte file → 200, `Content-Length: 0` |
| 43 | `missing_file_on_disk_404` | Item in DB, file deleted → 404 |
| 44 | `stream_publishes_stream_started_event` | Stream request → `StreamStarted` event published on EventBus |

---

## 13. Dependency Changes

### `crates/api/Cargo.toml`

```
[dependencies]
tokio-util = { version = "0.7", features = ["io"] }   # ReaderStream for file streaming

[dev-dependencies]
tempfile = "3"                                          # Temp files for integration tests
```

### `crates/core/Cargo.toml`

No new dependencies needed. Existing `tokio` with `process,macros,time` is
sufficient — `StreamService` does no FS I/O.

---

## 14. Edge Cases — Complete Audit

| # | Scenario | Expected behavior |
|---|---|---|
| E1 | File size 0 (empty file) | 200, `Content-Length: 0`, `Accept-Ranges: bytes` |
| E2 | `Range: bytes=0-` on 0-byte file | 416 — no bytes to satisfy |
| E3 | `Range: bytes=-1` on 0-byte file | 416 — suffix unsatisfiable |
| E4 | Range start exactly equals file_size | 416 — byte at index N doesn't exist for N-size file |
| E5 | Range start > end after parsing | 416 — `bytes=500-400` is unsatisfiable |
| E6 | Range with whitespace (`bytes = 0 - 100`) | Valid — trim and parse |
| E7 | Multiple Range headers | Take first (v1 behavior) |
| E8 | `bytes=0-0` on 1-byte file | 206, `Content-Range: bytes 0-0/1`, 1 byte body |
| E9 | File path with Unicode characters | `tokio::fs` handles native OS paths |
| E10 | Concurrent streams of same file | Each opens independent `File` handle — Linux allows concurrent reads |
| E11 | Client disconnects mid-stream | `ReaderStream` stops producing; file handle dropped |
| E12 | `.iso` file extension | `application/x-iso9660-image` |
| E13 | Music file (`.flac`) | `audio/flac` |
| E14 | `.m4a` file (audio-only MP4 container) | `audio/mp4` (extension-based) |
| E15 | `mtime` mismatch: file updated since scan | Use real file size from `file.metadata()`, not stale DB `size` |
| E16 | `missing_since` IS NULL but file gone from disk | `tokio::fs::File::open` returns `NotFound` → handler maps to 404 |
| E17 | Item marked `missing_since` by scanner | `StreamService` returns `StreamError::FileMissing` → 404 |
| E18 | File on network mount (NFS/SMB) temporarily unavailable | May hang at OS level — no v1 timeout wrapper (defer to future task) |
| E19 | Stream restarted for same item | `start_session` upserts → position resets to 0, `created_at` preserved |
| E20 | No probe data available | Content-type from extension; `duration_seconds = 0.0` in session |
| E21 | `Range` with unit other than `bytes` (e.g., `tokens=0-100`) | `Unsatisfiable` → 416 |

---

## 15. ADR Compliance

| ADR | Requirement | How we comply |
|---|---|---|
| ADR-002 | Axum, streaming via tower middleware | Handler builds `Response` with `Body::from_stream(ReaderStream::new(...))` |
| ADR-006 | thiserror in core, anyhow→HTTP in api | `StreamError` is thiserror; handler maps fs errors to 404/500 |
| ADR-013 | Testing mandatory | 44 named tests across service + handler (see §12) |
| ADR-014 | No SQL outside models/ | `StreamService` calls existing `media_item::find_by_id`, `technical_info::find_optional` — no new SQL |
| ADR-016 | Blocking work in spawn_blocking | `tokio::fs::File` is async; `ReaderStream` is async streaming |
| ADR-017 | DTOs in dto modules | No new DTOs — streaming returns raw bytes, not JSON |
| ADR-021 | Dependency direction | core → no HTTP; handler → core services |
| ADR-022 | Business logic in services | Content-type resolution + range parsing in `StreamService`; handler only does I/O + HTTP |
| ADR-023 | Module encapsulation | `StreamService` is one module in `services/stream.rs` |
| ADR-025 | Domain events for side effects | `StreamStarted` event published after session creation |
| ADR-027 | One capability per service | `StreamService`: one capability (direct-play streaming metadata resolution) |

---

## 16. Verification

```bash
cargo fmt --all
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
bash scripts/verify.sh
bash scripts/critic.sh
```

---

## 17. Future Seams (for MAR-028)

The capability-negotiation layer (MAR-028) will wrap this endpoint:

- **Decision point:** Before serving raw bytes, MAR-028 checks whether the
  client CAN play the container/codec as-is. If not, it routes to the
  transcoding pipeline instead of calling this handler.
- **Seam location:** The `resolve_metadata` → open-file → stream flow in the
  handler is the logical seam. MAR-028 will insert a `can_direct_play()` check
  after step 2 and before step 3, falling back to a transcode endpoint if the
  client can't handle the format.
- **No v1 change needed:** This task serves raw bytes unconditionally — the
  "guess and transcode" anti-pattern is explicitly avoided.

---

## 18. Open Questions — Resolved

| Question | Decision |
|---|---|
| Include `StreamStarted` domain event? | **Yes** — published by handler after `start_session` succeeds |
| Include HEAD request support? | **Yes** — same headers as GET, no body |
| Include `Content-Disposition: inline`? | **Yes** — with `filename` parameter from basename |
| Use `tokio_util::io::ReaderStream`? | **Yes** — added as api crate dependency |
