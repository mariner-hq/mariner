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

### 10.1 `TranscodeService` unit tests (`crates/core/src/services/transcode.rs`, `#[cfg(test)]`)

Requires: `test-utils` feature + seeded in-memory DB (for probe data).
The runner is injected as a `StubTranscodeRunner` so no real ffmpeg is needed.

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

---

# MAR-028: Software Transcoding (ffmpeg) — Implementation Plan

Last updated: 2026-08-02

---

## 1. Overview

MAR-027 serves raw bytes unconditionally. MAR-028 adds the capability-decision
layer: when a client sends a target profile (e.g. "I need h264+aac in mp4"),
the handler compares the probed source format against that profile. If
compatible → direct play (MAR-027 path). If incompatible → spawn ffmpeg,
transcode in real-time, and stream stdout as the HTTP response body.

Backward compatibility: clients that do NOT send a profile get direct play
(the existing MAR-027 behavior). Clients that DO send a profile get the
decision layer.

---

## 2. Architecture

```
┌──────────────────────────────────────────────────────────────────┐
│  api/routes/stream.rs  (modified)                                 │
│  GET /api/v1/items/:id/stream?container=X&video_codec=Y&audio_codec=Z │
│                                                                   │
│  1. resolve_metadata(item_id) → StreamMetadata + probe data       │
│  2. Parse optional transcode profile from query params            │
│  3. IF profile present:                                           │
│       can_direct_play(source_probe, client_profile)?               │
│         YES → direct play (existing MAR-027 path)                 │
│         NO  → transcode via TranscodeService                      │
│     ELSE: direct play (existing behavior, backward compatible)    │
│  4. Direct play: open file, seek, stream (unchanged)              │
│  5. Transcode: spawn ffmpeg, pipe stdout → chunked 200 response   │
└──────────────────┬───────────────────────────────────────────────┘
                   │
┌──────────────────▼───────────────────────────────────────────────┐
│  core/services/transcode.rs  —  TranscodeService (ADR-027)        │
│                                                                   │
│  can_direct_play(source, profile) -> bool  (pure, static)         │
│    ├─ Container match (comma-split probe vs profile)              │
│    ├─ Video codec match (case-insensitive)                        │
│    └─ Audio codec match (case-insensitive)                        │
│                                                                   │
│  start_transcode(input, profile) -> TranscodeSession              │
│    └─ Delegates to TranscodeRunner trait (testable)              │
│                                                                   │
│  TranscodeRunner trait (async_trait, Send + Sync)                 │
│    └─ FfmpegRunner: spawns ffmpeg, returns stdout stream          │
│                                                                   │
│  TranscodeSession                                                 │
│    ├─ Holds tokio::process::Child (killed on Drop)               │
│    └─ Provides stdout as async byte stream                       │
└──────────────────────────────────────────────────────────────────┘
```

### Layer responsibilities

| Layer | Owns | Does NOT own |
|---|---|---|
| `crates/core/src/transcode.rs` | Runner trait, subprocess spawning, process lifecycle, error types (mirrors `probe.rs`) | Decision logic, codec/container mappings |
| `TranscodeService` (core) | Decision logic, ffmpeg flag construction, codec/container mappings | HTTP headers, response body construction |
| Handler (api) | Query-param parsing, orchestrating direct-play vs transcode, wrapping stdout in HTTP body | Codec comparison, ffmpeg flags |

---

## 3. New Types

### 3.1 `TranscodeProfile` (core/services/transcode.rs)

```rust
/// A client's requested output format — "what one container+codec combo
/// do you want" (v1 design decision: single profile, not a matrix).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TranscodeProfile {
    /// Target container, e.g. "mp4", "webm", "mkv".
    pub container: String,
    /// Target video codec, e.g. "h264", "h265", "vp9".
    /// `None` for audio-only streams.
    pub video_codec: Option<String>,
    /// Target audio codec, e.g. "aac", "mp3", "opus".
    /// `None` for video-only streams.
    pub audio_codec: Option<String>,
}
```

### 3.2 `TranscodeError` (core/services/transcode.rs)

```rust
#[derive(Error, Debug, Clone, PartialEq, Eq)]
pub enum TranscodeError {
    /// ffmpeg executable not on PATH.
    #[error("transcoder not found: {0}")]
    TranscoderNotFound(String),

    /// ffmpeg exited with a non-zero status.
    #[error("transcode failed (exit {status}): {stderr}")]
    TranscodeFailed { status: String, stderr: String },

    /// ffmpeg could not be spawned (I/O error).
    #[error("failed to spawn transcoder: {0}")]
    SpawnError(String),

    /// The target profile specifies a codec/container combination that
    /// we don't have a mapping for.
    #[error("unsupported transcode target: {0}")]
    UnsupportedTarget(String),
}
```

### 3.3 `TranscodeSession` + `TranscodeStream` (core/transcode.rs)

```rust
/// A running ffmpeg process streaming transcoded output.
///
/// The child process is killed when the session is dropped. The handler
/// wraps both the session and its stdout in a [`TranscodeStream`] that
/// implements [`futures::Stream`] — when the HTTP body stream is dropped
/// (client disconnects or the stream finishes), `TranscodeStream` is
/// dropped, `TranscodeSession` is dropped, and ffmpeg is killed.
pub struct TranscodeSession {
    child: tokio::process::Child,
}

impl TranscodeSession {
    /// Take stdout WITHOUT consuming the session. The session must be kept
    /// alive while the returned stdout is read — dropping the session kills
    /// the child. `into_stdout(self)` would drop the session immediately
    /// and kill ffmpeg before any bytes are streamed.
    pub fn take_stdout(&mut self) -> tokio::process::ChildStdout {
        self.child.stdout.take()
            .expect("stdout was piped at spawn time")
    }
}

impl Drop for TranscodeSession {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

/// Wraps a transcode session + its stdout stream so the session lives
/// as long as the stream is being read. Implements [`futures::Stream`]
/// by delegating to the inner [`ReaderStream`].
///
/// On drop: the session is dropped → `TranscodeSession::Drop` →
/// `child.start_kill()` → ffmpeg killed. No orphan processes.
struct TranscodeStream {
    _session: TranscodeSession,
    stdout: ReaderStream<tokio::process::ChildStdout>,
}

impl futures::Stream for TranscodeStream {
    type Item = Result<bytes::Bytes, std::io::Error>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        std::pin::Pin::new(&mut self.stdout).poll_next(cx)
    }
}
```

### 3.4 `TranscodeRunner` trait (core/services/transcode.rs)

```rust
/// Runs a transcode subprocess — injectable for testing.
/// Same pattern as [`ProbeRunner`](crate::probe::ProbeRunner).
#[async_trait]
pub trait TranscodeRunner: Send + Sync {
    /// Spawn a transcode for `input` targeting `profile`.
    async fn run(
        &self,
        input: &Path,
        profile: &TranscodeProfile,
    ) -> Result<TranscodeSession, TranscodeError>;
}
```

---

## 4. Decision Logic (`TranscodeService::can_direct_play`)

### Matching rules

| Field | Source (probe) | Client profile | Match rule |
|---|---|---|---|
| Container | `format.format_name` (comma-sep, e.g. "matroska,webm") | Single container (e.g. "mp4") | Split source on comma; any token == profile (case-insensitive) |
| Video codec | `video_codec` (e.g. "h264") | `video_codec` (e.g. "h264") | Exact match, case-insensitive. If source has no video and profile has no video → match. If one has video and the other doesn't → no match. |
| Audio codec | `audio_codec` (e.g. "aac") | `audio_codec` (e.g. "aac") | Same rule as video codec. |

### Special cases

| Scenario | Result |
|---|---|
| No probe data (`media_technical_info` absent) + profile present | Direct play (can't compare codecs — safest fallback. We can't transcode because we don't know the source codecs to construct ffmpeg flags) |
| Source is audio-only (no video codec), profile has video codec | No match → transcode |
| Source has video, profile is audio-only | No match → transcode |
| Source container is empty string or None | No container match → transcode |

### Function signature

```rust
impl TranscodeService {
    /// Decide whether the probed source can be served directly to a client
    /// that only supports `profile`.
    pub fn can_direct_play(
        source: Option<&MediaTechnicalInfo>,
        profile: &TranscodeProfile,
    ) -> bool
}
```

---

## 5. ffmpeg Invocation

### Command construction

Explicit argument vector, no shell interpolation (same safety rule as probe.rs):

```rust
tokio::process::Command::new("ffmpeg")
    .arg("-hide_banner")
    .arg("-loglevel").arg("error")
    .arg("-i").arg(input_path)
    .arg("-c:v").arg(video_encoder)    // omitted if source has no video
    .arg("-c:a").arg(audio_encoder)    // omitted if source has no audio
    .arg("-f").arg(container)
    .arg("-movflags").arg("frag_keyframe+empty_moov")  // MP4 streaming
    .arg("pipe:1")
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .kill_on_drop(true)
    .spawn()
```

### Encoder mapping (profile → ffmpeg encoder name)

| Profile video_codec | ffmpeg `-c:v` |
|---|---|
| `"h264"` | `libx264` |
| `"h265"` / `"hevc"` | `libx265` |
| `"vp9"` | `libvpx-vp9` |
| `"vp8"` | `libvpx` |
| `"av1"` | `libaom-av1` |

| Profile audio_codec | ffmpeg `-c:a` |
|---|---|
| `"aac"` | `aac` |
| `"mp3"` | `libmp3lame` |
| `"opus"` | `libopus` |
| `"vorbis"` | `libvorbis` |
| `"flac"` | `flac` |

### Container flags

| Profile container | ffmpeg `-f` | Extra flags |
|---|---|---|
| `"mp4"` | `mp4` | `-movflags frag_keyframe+empty_moov` (streamable) |
| `"webm"` | `webm` | — |
| `"mkv"` | `matroska` | — |
| `"ogg"` | `ogg` | — |

### Audio-only / video-only

- If source has no video stream → omit `-c:v` entirely
- If source has no audio stream → omit `-c:a` entirely
- ffmpeg handles this gracefully

---

## 6. Handler Modifications

### Query parameters (new, optional)

```
GET /api/v1/items/:id/stream?container=mp4&video_codec=h264&audio_codec=aac
```

All three are optional. When absent, the handler behaves exactly as MAR-027.
When present, they form a `TranscodeProfile` and the decision layer activates.

### Modified handler flow

```
1. resolve_metadata(item_id) → StreamMetadata (unchanged, no new fields)
2. Check file exists: tokio::fs::metadata(path) → 404 if missing
3. Create session + publish event (GET only) — UNIFIED, before decision
4. Parse optional ?container=&video_codec=&audio_codec= from query
5. IF profile present:
     a. Fetch MediaTechnicalInfo from DB (conditional, one extra query)
     b. can_direct_play(Some(&tech_info), profile)?
        YES → direct play (steps 6-7 below)
        NO  → transcode (step 8)
   ELSE:
     direct play (steps 6-7 below, backward compatible)
6. [Direct play] Open file, get real file size
7. [Direct play] Parse Range → build 200/206/416 response (unchanged MAR-027)
8. [Transcode]
   a. Spawn ffmpeg via TranscodeService::start_transcode → TranscodeSession
   b. Wrap session + stdout in TranscodeStream
   c. Build 200 chunked response, Content-Type from target profile
   d. Body: Body::from_stream(transcode_stream)
```

This flow:
- **Unifies session creation** before the decision (no duplication between
  direct-play and transcode branches)
- **Preserves MAR-027 backward compatibility** — no profile → exact same
  path as today
- **Checks file existence once** via `tokio::fs::metadata` before session
  creation (404 if missing, for both paths)

### Why NOT extend `StreamMetadata`

The plan initially proposed adding `video_codec` and `audio_codec` to
`StreamMetadata`. But `can_direct_play` also needs the raw `container`
string (e.g. `"matroska,webm"`) for comma-split matching — not the
resolved MIME that `StreamMetadata.content_type` holds. Adding all three
fields would just recreate `MediaTechnicalInfo` inside `StreamMetadata`.

**Instead:** fetch `MediaTechnicalInfo` conditionally, only when a profile
is present. One extra DB query per transcode request is negligible next to
the ffmpeg spawn that typically follows. `StreamMetadata` stays unchanged.

### Transcode response

```
HTTP/1.1 200 OK
Content-Type: video/mp4
Transfer-Encoding: chunked
Accept-Ranges: none
Content-Disposition: inline; filename="movie.mp4"
```

- No `Content-Length` (output size is unknown ahead of time)
- `Accept-Ranges: none` (Range requests not supported for transcoded output in v1)
- Body: ffmpeg stdout stream, killed on client disconnect via `TranscodeSession::Drop`

---

## 7. Files to Create

| File | Purpose |
|---|---|
| `crates/core/src/transcode.rs` | `TranscodeRunner` trait, `FfmpegRunner`, `StubTranscodeRunner`, `TranscodeSession`, `TranscodeError` — mirrors `probe.rs` pattern |
| `crates/core/src/services/transcode.rs` | `TranscodeService` (ADR-027), `TranscodeProfile`, `can_direct_play()`, encoder/container mappings, `start_transcode()` delegation |

## 8. Files to Modify

| File | Changes |
|---|---|
| `crates/core/src/lib.rs` | Add `pub mod transcode;` |
| `crates/core/src/services/mod.rs` | Add `pub mod transcode;` + re-exports |All review fixes applied and verified. Summary of changes from the review:

| # | Issue | Fix |
|---|---|---|
| 🔴 | HEAD Content-Length: 0 | Hoisted `tokio::fs::metadata` before the GET block — `file_size` now available for both HEAD and GET. Updated HEAD test to assert exact `"1024"`. |
| 🟡 | FS errors all → 404 | Match on `ErrorKind::NotFound` (404 with no path leak) vs other errors (500 + logged). |
| 🟡 | Double `metadata` call | Single `metadata` call, result saved and reused for both existence check and file size. |
| 🟡 | Plan 502 vs actual 500 | Updated plan's error table: 500 with rationale (ffmpeg is a processor, not a gateway). |
| 🟡 | Missing docs | `.agents/context.md`: TranscodeService in service layer, query params on router table. `docs/architecture.md` §11: transcoding marked shipped. |
| 🟡 | DB probe error swallowed | `tracing::warn!` on failed probe fetch instead of silent `.unwrap_or(None)`. |
| 🟢 | `.expect()` no comment | Added `// Trivially safe: stdout is piped at spawn time` comment. |

652 tests, clippy `-D warnings`, `bash scripts/verify.sh` — all green.
| `crates/core/src/lib.rs` | Add transcode types to `pub use services::` |
| `crates/api/src/routes/stream.rs` | Add query-param parsing, `can_direct_play` call, transcode path with ffmpeg stdout streaming; add `TranscodeService` extraction |
| `crates/api/src/lib.rs` | Add `transcode_service: TranscodeService` to `AppState` + `FromRef` impl |
| `crates/api/src/error.rs` | Add `From<TranscodeError> for ApiError` mapping |
| `.agents/context.md` | Router table: mark profile params; service layer: TranscodeService; events (none new for MAR-028) |
| `docs/architecture.md` | §5 Request Lifecycle: add transcode flow branch |
| `docs/api-endpoint-roadmap.md` | Mark transcoding as shipped |

---

## 9. Error Mapping

| `TranscodeError` | HTTP | `code` |
|---|---|---|
| `TranscoderNotFound` | 500 | `internal_server_error` |
| `TranscodeFailed` | 500 | `internal_server_error` (ffmpeg is a processing step, not an upstream gateway — 502 reserved for external provider failures) |
| `SpawnError` | 500 | `internal_server_error` |
| `UnsupportedTarget` | 422 | `unprocessable_entity` (client asked for an unsupported codec) |

---

## 10. Test Plan

### 10.1 `TranscodeService` unit tests (`crates/core/src/services/transcode.rs`, `#[cfg(test)]`)

| # | Test | What it verifies |
|---|---|---|
| 1 | `can_direct_play_exact_match` | Source h264+aac in mp4, profile h264+aac in mp4 → true |
| 2 | `can_direct_play_container_mismatch` | Source in mkv, profile wants mp4 → false |
| 3 | `can_direct_play_video_codec_mismatch` | Source h265, profile wants h264 → false |
| 4 | `can_direct_play_audio_codec_mismatch` | Source ac3, profile wants aac → false |
| 5 | `can_direct_play_case_insensitive` | Source H264+AAC, profile h264+aac → true |
| 6 | `can_direct_play_container_comma_split` | Source "matroska,webm", profile "webm" → true |
| 7 | `can_direct_play_no_probe_data` | Source None → true (fall back to direct play) |
| 8 | `can_direct_play_audio_only_source_video_profile` | No video in source, profile wants video → false |
| 9 | `can_direct_play_video_only_source_audio_profile` | No audio in source, profile wants audio → false |
| 10 | `can_direct_play_audio_only_match` | Source aac in m4a, profile aac in m4a, both no video → true |
| 11 | `encoder_mapping_h264` | Profile h264 → ffmpeg `-c:v libx264` |
| 12 | `encoder_mapping_vp9` | Profile vp9 → ffmpeg `-c:v libvpx-vp9` |
| 13 | `encoder_mapping_unknown_video_codec` | Unknown codec → `UnsupportedTarget` |
| 14 | `container_mapping_mp4` | MP4 target includes `-movflags frag_keyframe+empty_moov` |

### 10.2 `FfmpegRunner` tests

| # | Test | What it verifies |
|---|---|---|
| 15 | `ffmpeg_not_found` | ffmpeg not on PATH → `TranscoderNotFound` |
| 16 | `transcode_successful` | Valid input file → process spawns, stdout is readable |
| 17 | `transcode_bad_input` | Non-media file → ffmpeg exits non-zero → `TranscodeFailed` |

Note: Tests 16-17 require `ffmpeg` on PATH (or a stub binary). Follow the
same injection pattern as probe.rs: `TranscodeRunner` trait with a stub
implementation for CI.

### 10.3 Handler integration tests (`crates/api/src/routes/stream.rs`)

| # | Test | What it verifies |
|---|---|---|
| 18 | `no_profile_direct_plays` | No query params → direct play (MAR-027 behavior preserved) |
| 19 | `compatible_profile_direct_plays` | mp4+h264+aac profile + mp4+h264+aac source → 200 direct play, no ffmpeg spawned |
| 20 | `incompatible_profile_transcodes` | webm+vp9+opus profile + mp4+h264+aac source → 200 transcode, chunked body |
| 21 | `no_probe_data_direct_plays` | No technical_info, profile present → direct play (safe fallback) |
| 22 | `transcode_content_type_from_profile` | Profile mp4 → Content-Type: video/mp4 |
| 23 | `transcode_accept_ranges_none` | Transcode response → `Accept-Ranges: none` |
| 24 | `transcode_no_content_length` | Transcode response → no Content-Length header |
| 25 | `ffmpeg_failure_surfaces_error` | Bad input → 502 Bad Gateway (not hung request) |
| 26 | `transcode_creates_playback_session` | Transcode GET → playback_state row created (same as direct play) |
| 27 | `client_disconnect_kills_ffmpeg` | Abort the request mid-stream → ffmpeg process is killed |

### 10.4 `TranscodeService::start_session` tests (playback.rs extended)

| # | Test | What it verifies |
|---|---|---|
| 28 | `start_session_via_transcode` | Session created during transcode flow (already tested in integration test 26) |

---

## 11. Edge Cases — Complete Audit

| # | Scenario | Expected |
|---|---|---|
| E1 | No probe data + profile present | Direct play (safe fallback) |
| E2 | ffmpeg not installed | `TranscoderNotFound` → 500 |
| E3 | Client disconnects mid-transcode | `TranscodeSession::Drop` kills ffmpeg, no orphan process |
| E4 | ffmpeg exits with error mid-stream | Stream ends early; client sees truncated response (acceptable v1) |
| E5 | Transcode of audio-only file (flac) | No `-c:v`, only `-c:a` |
| E6 | Transcode of video-only file (no audio track) | No `-c:a`, only `-c:v` |
| E7 | Range header with transcode | Ignored — transcode always serves full file in v1 |
| E8 | HEAD request with transcode | Same as direct play HEAD — 200 with Content-Type, no body, no session |
| E9 | Unicode file path | Same handling as direct play — tokio handles OS paths |
| E10 | Concurrent transcodes | Each gets its own ffmpeg process (process-per-request) |
| E11 | Transcode to same container as source but different codec | Still transcodes — container match alone isn't enough; all three fields must match |
| E12 | Empty container in profile | Treated as no-match → transcode |
| E13 | Source has subtitle streams | Subtitle streams ignored by ffmpeg default (no `-map` flags) — correct v1 behavior |
| E14 | Profile with codec we don't support (e.g. "prores") | `UnsupportedTarget` → 422 |

---

## 12. ADR Compliance

| ADR | Requirement | How we comply |
|---|---|---|
| ADR-002 | Axum/tokio — streaming response body | `Body::from_stream` wrapping ffmpeg stdout via `ReaderStream` |
| ADR-006 | thiserror in core, no unwrap | `TranscodeError` is thiserror-derived; `ChildStdout::take().expect()` is the only expect (trivially safe — stdout is piped at spawn) |
| ADR-012 | Documentation sync | `docs/architecture.md` updated with transcode flow |
| ADR-013 | Testing mandatory | 28 named tests across service + handler |
| ADR-014 | No SQL outside models/ | `TranscodeService` has no DB access (pure compute service) |
| ADR-016 | Blocking in spawn_blocking | `tokio::process::Command` is async; streaming via `ReaderStream` is async |
| ADR-017 | DTOs in dto modules | No new DTOs — streaming returns raw bytes |
| ADR-021 | Dependency direction | core → no HTTP; handler → core services |
| ADR-022 | Business logic in services | Decision logic + ffmpeg flags in `TranscodeService`; handler only parses query params + builds HTTP response |
| ADR-025 | Domain events | None new — `StreamStarted` already published (same session path) |
| ADR-027 | One capability per service | `TranscodeService`: one capability (software transcoding) |

---

## 13. Verification

```bash
cargo fmt --all
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
bash scripts/verify.sh
bash scripts/critic.sh
```

---

## 14. Future Seams (for MAR-029 — NVENC)

- **Runner trait:** `TranscodeRunner` is the injection point. MAR-029 adds an
  `NvencRunner` that implements the same trait with `-c:v h264_nvenc` instead
  of `-c:v libx264`.
- **Startup detection:** MAR-029 will probe `ffmpeg -encoders | grep nvenc` at
  `AppState` construction time and select the runner accordingly.
- **Fallback chain:** If `NvencRunner::run` fails at runtime, the
  `TranscodeService` can catch the error and retry with the software runner —
  a transparent degradation that the handler never sees.

---

## 15. Open Questions — Resolved

| Question | Decision |
|---|---|
| Profile format? | Three optional query params: `?container=&video_codec=&audio_codec=` |
| What if no probe data? | Direct play (safe fallback — can't compare, can't say incompatible) |
| Range support during transcode? | Deferred to v2 — transcode serves full file only |
| Kill ffmpeg on disconnect? | Yes — `TranscodeSession::Drop` calls `start_kill()` |
| Extend `StreamMetadata` vs separate query? | Extend `StreamMetadata` with `video_codec` + `audio_codec` |
| Transcode `Content-Type`? | From target profile container (e.g. `video/mp4`) |

---

# MAR-029: Hardware Transcoding (NVENC) — Implementation Plan

Last updated: 2026-08-02

---

## 1. Overview

MAR-028 uses software encoders (`libx264`, `libx265`, etc.) via ffmpeg.
MAR-029 adds GPU-accelerated encoding via NVIDIA NVENC as an upgrade path:
when NVENC is available, use `h264_nvenc`/`hevc_nvenc` instead of the
software equivalents. If NVENC is unavailable at startup, or a hardware
attempt fails at runtime, the system degrades transparently to MAR-028's
software path — the client never sees an error.

This is a narrow, additive task. No handler changes. No new endpoints.
The `TranscodeRunner` trait from MAR-028 is the injection point.

---

## 2. Architecture

```
┌──────────────────────────────────────────────────────────────────┐
│  AppState::new()  —  startup detection                            │
│                                                                   │
│  1. Call detect_nvenc() — spawn ffmpeg -encoders, grep nvenc     │
│  2. YES → TranscodeService::with_nvenc(software, nvenc)          │
│     NO  → TranscodeService::with_default_runner() (unchanged)    │
└──────────────────────────────────────────────────────────────────┘

┌──────────────────────────────────────────────────────────────────┐
│  TranscodeService::start_transcode  —  try-hardware-then-software  │
│                                                                   │
│  1. Resolve SOFTWARE encoder names (libx264, aac, …)             │
│  2. IF hardware_runner is Some                                    │
│       AND nvenc_video_encoder_for(profile.video_codec) is Some   │
│       a. Resolve HARDWARE encoder names (h264_nvenc, …)          │
│       b. Try hardware_runner.run(hw_encoders)                     │
│       c. IF success → return session                             │
│       d. IF failure → log warning, fall through to software      │
│  3. Try software_runner.run(sw_encoders) — same as MAR-028       │
└──────────────────────────────────────────────────────────────────┘
```

### What changes

| Component | Change |
|---|---|
| `crates/core/src/transcode.rs` | Add `NvencRunner` implementing `TranscodeRunner` |
| `crates/core/src/services/transcode.rs` | Add `hardware_runner: Option<Arc<dyn TranscodeRunner>>`, `nvenc_video_encoder_for()`, `detect_nvenc()`, try-hardware-then-software in `start_transcode` |
| `crates/api/src/lib.rs` | Call `detect_nvenc()` in `AppState::new()`, construct service accordingly |

### What does NOT change

- Handler (`routes/stream.rs`) — zero changes
- `can_direct_play` — zero changes
- Audio encoder mapping — zero changes (NVENC doesn't handle audio)
- Container flags — zero changes

---

## 3. New Types / Functions

### 3.1 `NvencRunner` (core/transcode.rs)

```rust
/// Hardware-accelerated transcoding via NVIDIA NVENC.
/// Implements [`TranscodeRunner`] — same trait as [`FfmpegRunner`].
#[derive(Debug, Clone, Default)]
pub struct NvencRunner;

#[async_trait]
impl TranscodeRunner for NvencRunner {
    async fn run(&self, input: &Path, video_encoder: &str,
                 audio_encoder: &str, container_format: &str,
                 extra_flags: &[&str]) -> Result<TranscodeSession, TranscodeError> {
        // Same command construction as FfmpegRunner, but uses
        // hardware encoder names (h264_nvenc, hevc_nvenc, …)
        // passed in by the service.
    }
}
```

`NvencRunner` uses the same `ffmpeg` binary — it's just a different encoder
flag. The runner struct itself is a marker; the service provides the encoder
names.

### 3.2 `nvenc_video_encoder_for` (core/services/transcode.rs)

Maps profile video codecs to NVENC encoder names:

| Profile codec | NVENC encoder |
|---|---|
| `h264` | `h264_nvenc` |
| `h265` / `hevc` | `hevc_nvenc` |
| `av1` | `av1_nvenc` |
| `vp8`, `vp9`, other | `None` (NVENC doesn't support — fall back to software) |

### 3.3 `detect_nvenc` (core/services/transcode.rs)

```rust
/// Check whether NVENC is available by probing ffmpeg's encoder list.
/// Called once at startup (~1s). Acceptable for home-server use.
///
/// The executable path is injectable for testing via
/// [`detect_nvenc_with_ffmpeg`].
pub async fn detect_nvenc() -> bool {
    detect_nvenc_with_ffmpeg("ffmpeg").await
}

/// Same as [`detect_nvenc`] but with an explicit ffmpeg path (for testing
/// — pass a nonexistent path to assert NVENC-unavailable behavior).
pub async fn detect_nvenc_with_ffmpeg(ffmpeg_path: &str) -> bool {
    let output = tokio::process::Command::new(ffmpeg_path)
        .args(["-hide_banner", "-encoders"])
        .output()
        .await;
    match output {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            stdout.contains("h264_nvenc")
            // FUTURE: per-codec detection (h264/hevc/av1) to avoid
            // repeated runtime fallback on GPUs that support h264
            // but not hevc NVENC (GTX 600-series — nearly extinct).
        }
        Err(_) => false,
    }
}
```

### 3.4 Modified `TranscodeService` struct

```rust
#[derive(Clone)]
pub struct TranscodeService {
    software_runner: Arc<dyn TranscodeRunner>,     // always present
    hardware_runner: Option<Arc<dyn TranscodeRunner>>, // None if NVENC unavailable
    semaphore: Arc<Semaphore>,
}
```

New constructors:
- `with_nvenc(software, nvenc)` — both runners, hardware-first
- `with_default_runner()` — software only (unchanged, used when NVENC absent)

### 3.5 Modified `start_transcode` flow

```rust
pub async fn start_transcode(&self, input: &Path, profile: &TranscodeProfile) -> Result<TranscodeSession, TranscodeServiceError> {
    let _permit = self.semaphore.acquire().await...;
    
    // Resolve software encoder names (always needed as fallback).
    let (container_fmt, base_flags) = container_args(...)?;
    let sw_video_enc = video_encoder_for(profile.video_codec)?;
    let sw_audio_enc = audio_encoder_for(profile.audio_codec)?;
    let extra_flags = build_extra_flags(base_flags, sw_video_enc, sw_audio_enc);
    
    // Try hardware path if available and codec-compatible.
    if let Some(ref hw) = self.hardware_runner {
        if let Some(hw_video) = nvenc_video_encoder_for(profile.video_codec) {
            match hw.run(input, hw_video, sw_audio_enc, container_fmt, &extra_flags).await {
                Ok(session) => return Ok(session),
                Err(e) => {
                    tracing::warn!(error = %e, "NVENC transcode failed, falling back to software");
                    // Fall through to software.
                }
            }
        }
    }
    
    // Software path (original MAR-028, also the fallback).
    self.software_runner.run(input, sw_video_enc, sw_audio_enc, container_fmt, &extra_flags).await
}
```

---

## 4. Files to Create

None — purely additive to existing files.

## 5. Files to Modify

| File | Changes |
|---|---|
| `crates/core/src/transcode.rs` | Add `NvencRunner` struct + `TranscodeRunner` impl |
| `crates/core/src/services/transcode.rs` | Add `hardware_runner` field, `nvenc_video_encoder_for()`, `detect_nvenc()` + `detect_nvenc_with_ffmpeg()`, `with_nvenc()` constructor, try-hardware-then-software in `start_transcode`. Refactor `-vn`/`-an` flag building into a `build_extra_flags` helper. |
| `crates/api/src/lib.rs` | Call `detect_nvenc()` in `AppState::new()`, use `with_nvenc()` or `with_default_runner()` accordingly |
| `.agents/context.md` | Note NVENC-only scope, fallback-to-software behavior |
| `docs/architecture.md` | §11: mark hardware transcoding as shipped (NVENC-only) |

---

## 6. Test Plan

### 6.1 Unit tests (`crates/core/src/services/transcode.rs`)

| # | Test | What it verifies |
|---|---|---|
| 1 | `nvenc_encoder_h264` | `nvenc_video_encoder_for("h264")` → `Some("h264_nvenc")` |
| 2 | `nvenc_encoder_hevc` | `nvenc_video_encoder_for("hevc")` → `Some("hevc_nvenc")` |
| 3 | `nvenc_encoder_unsupported` | `nvenc_video_encoder_for("vp9")` → `None` |
| 4 | `detect_nvenc_returns_false_when_ffmpeg_absent` | `detect_nvenc_with_ffmpeg("/nonexistent/ffmpeg")` → `false` |

### 6.2 Service integration tests (`crates/core/src/services/transcode.rs`)

| # | Test | What it verifies |
|---|---|---|
| 5 | `nvenc_available_routes_to_hardware` | Service with both runners, compatible profile → hardware runner called, software not |
| 6 | `nvenc_unavailable_routes_to_software` | Service with only software runner → software path (unchanged behavior) |
| 7 | `nvenc_runtime_failure_falls_back_to_software` | Hardware runner returns error → software runner called, request succeeds |
| 8 | `nvenc_unsupported_codec_falls_back_to_software` | Profile has vp9 → `nvenc_video_encoder_for` returns None → software path used |

Tests 5-7 use a `RecordingTranscodeRunner` that counts how many times it was called and returns success or failure as configured.

### 6.3 Handler tests

No new handler tests — the handler is unchanged. Existing transcode integration
tests (compatible → direct, incompatible → transcode, session creation) continue
to pass with the default software-only service.

---

## 7. ADR Compliance

| ADR | How we comply |
|---|---|
| ADR-002 | No handler changes — HTTP layer unchanged |
| ADR-006 | `TranscodeError` already covers all failure modes; fallback path uses existing error types |
| ADR-013 | 8 new tests covering detection, encoder mapping, hardware path, runtime fallback |
| ADR-016 | `detect_nvenc()` uses `tokio::process::Command` (async) |
| ADR-021 | No new dependencies between layers |
| ADR-022 | Fallback logic in `TranscodeService` — handler doesn't know about hardware vs software |
| ADR-027 | `TranscodeService` still owns one capability (transcoding); NVENC is a runner implementation detail |

---

## 8. Verification

```bash
cargo fmt --all
cargo check --workspace --all-targets
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
bash scripts/verify.sh
```

---

## 9. Open Questions — Resolved

| Question | Decision |
|---|---|
| NVENC detection method? | `ffmpeg -encoders`, check for `h264_nvenc` in stdout — same pattern as startup checks in Jellyfin/Plex |
| What if `detect_nvenc` fails (ffmpeg not on PATH)? | Returns `false` → service uses software-only, no error surfaced |
| Runtime fallback: retry once or give up? | Retry once with software. If software also fails, return the software error (same as MAR-028) |
| NVENC + audio? | NVENC handles video only. Audio encoder stays the same (aac, libmp3lame, …) regardless of runner |
