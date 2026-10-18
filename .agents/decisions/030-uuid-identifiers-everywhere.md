# ADR-030: UUID identifiers everywhere
All entity ids are **UUID v7 strings** (`TEXT PRIMARY KEY`, RFC 9562),
generated application-side and bound into every INSERT — SQLite never
mints ids. Security-sensitive tokens (sessions, share tokens, HLS
session keys) use **UUID v4** for maximum randomness — they are never
range-scanned and don't benefit from time-ordering.
`INTEGER PRIMARY KEY AUTOINCREMENT` is gone from the schema.

### Rationale

1. **No race conditions on id generation.** AUTOINCREMENT relies on the
   database connection to mint ids; concurrent writers and cache/db
   splits can collide or corrupt relationships (the downloads table's
   old `MAX(id)+1` trick was a textbook example). UUIDs are minted
   client-side, collision-free across processes and restarts.
2. **Unguessable, non-enumerable ids.** Sequential ids leak library size
   and enable id-walking attacks on unauthenticated or token-scoped
   endpoints (guest shares, downloads).
3. **Pre-alpha timing.** No deployed databases existed, so migrations
   were rewritten in place (no data-migration burden). This window closes
   once a release ships.
4. **B-tree write locality (v7 over v4).** UUID v7 is time-ordered
   (millisecond timestamp + monotonic counter). In SQLite TEXT PKs, v7
   appends near the B-tree tail during bulk scanner inserts — reducing
   page splits and write amplification vs. randomly-distributed v4 PKs.
   `ORDER BY id` also becomes creation order for free, so "recently
   added" browsing needs no extra sort column. The v7-created timestamp
   is not considered sensitive for a personal media server.
5. **Security tokens stay v4.** Session tokens, share tokens, and HLS
   session keys are pure-random UUID v4 (`uuid::Uuid::new_v4()`). They
   are never used as table primary keys in range scans (lookups are
   always exact-match by token string), so v7's time-ordering gives no
   benefit. v4's full 122-bit randomness is the right choice for
   unguessable bearer credentials.

### Decisions

1. **30 id newtypes** (see `domain.rs`), each wrapping `String`,
   generated via `XxxId::new()` (`uuid::Uuid::now_v7`). `parse_str()`
   validates **and canonicalizes to hyphenated lowercase** UUID format
   (`ModelError::InvalidId`, 422 at the API) — input like
   `urn:uuid:...`, `{braced}`, or simple (no-hyphen) forms is accepted
   by the uuid crate's parser but is normalized before storage so
   equality comparisons and foreign-key lookups always match.
2. **Every repo INSERT binds `XxxId::new()` as `?1`** with `id` in the
   column list; `RETURNING id` returns the bound value. The only tables
   without an id column are share_tokens (token PK), user_libraries
   (composite PK), and `profile_preferences` (composite PK
   `(profile_id, key)`, amended MAR-155). The `app_settings` table is also
   a sanctioned composite-PK exception (key-as-PK); an earlier migration
   comment mis-cited it as "ADR-030 §8", which is the v7-vs-v4 split — this
   correction is the canonical list (amended MAR-155). `sessions` gained an
   opaque UUID v7 `id` PK so the admin device list revokes by id — the
   bearer token is a UNIQUE v4 column, never serialized to clients
   (migration `20260815000005_session_ids.sql`).
3. **API surface**: ids serialize as strings. Handlers use
   `Path(id): Path<String>` + `XxxId::parse_str(&id)?` (validates +
   canonicalizes — malformed ids get 422, not a misleading 404). DTO
   id fields are `String`.
4. **Id newtypes are opaque** (ADR-026): the inner `String` is private;
   construction is only via `XxxId::new()` or validated `parse_str()`/
   `FromStr`.
5. **Newtypes are non-Copy** (they wrap `String`) — reuse sites use
   `.clone()` or references.
6. **Ordering**: `ORDER BY <id>` is time-ordered (v7 timestamp +
   counter). Same-second ties on `created_at DESC, id DESC` (favorites,
   smart playlists) now list newest-inserted-first within a same-second
   bucket. Tests still pin timestamp ordering only. `users` lists order
   by `username` instead of id.
7. **Cache layout**: trickplay sprite dirs, subtitle cache dirs, and
   download cache files are keyed by the UUID string (paths are stored
   in the DB, so serving/cleanup are unaffected).
8. **v7 vs v4 split**: every **entity id** (30 newtypes in `domain.rs`)
   uses v7 via `XxxId::new()` → `Uuid::now_v7()`. Security **tokens**
   (session tokens, share tokens, HLS keys) use v4 via bare
   `Uuid::new_v4().to_string()` — they are never foreign-keyed by an
   entity and benefit from maximum randomness. Session tokens sit under
   an opaque UUID v7 `id` PK (revoke-by-id, §2); share tokens remain
   the token-as-PK case.

### Implications for future tasks

- New tables MUST use `TEXT PRIMARY KEY` + app-generated UUID v7; never
  add an AUTOINCREMENT id.
- Security-sensitive tokens (sessions, share tokens, HLS keys, future
  bearer credentials) MUST use UUID v4 for maximum randomness.
- New id fields MUST be newtypes from `domain.rs` (ADR-024) — never bare
  `String` or `i64`.
- Do not reintroduce numeric ordering assumptions on ids in tests or
  queries; order by a real timestamp/name column when ordering matters.
  `ORDER BY id` is creation order (v7 time-ordering) and may be relied
  on where that semantic is appropriate.

**Amendment (2026-09-02, MAR-045):** `marker_analysis` is the sanctioned
composite-natural-PK exception to "new tables MUST use `TEXT PRIMARY KEY`
+ app-generated UUID v7": its PK is `(show_id, season_id)`, no synthetic id.
The row IS the (show, season) analysis state — one row per pair by
definition (D-7) — so a synthetic id would add a column plus a unique index
for nothing, and the FK pair is unique by construction (a season belongs to
exactly one show). Both PK columns are the existing UUID id newtypes
(`ShowId`/`SeasonId`, TEXT, app-generated); season_id-alone lookups are
served by the dedicated `idx_marker_analysis_season_id` index (migration
20260830000004). The feature's other new table, `media_markers`, keeps a
UUID v7 `MediaMarkerId` PK like everything else — only `marker_analysis`
deviates.

**Amendment (2026-10-03):** the count of `id_type!` newtypes is no longer
"30" as stated above; it is 38 at this date (`ProfileId` and peers were
added by MAR-155). The rule itself is unchanged.

**Amendment (2026-10-04):** the `id_type!` newtypes now live in
`crates/types/src/domain.rs` (`mariner-types`), not `crates/core/src/domain.rs`
(ADR-073).

**Amendment (2026-10-09):** `search_index_rows` (ADR-081's FTS rowid map) is a
sanctioned composite-PK exception. It is a pure internal mapping table
`(entity_type, entity_id) → doc_rowid`, holds no entity identity of its own, is
never exposed, and exists solely so the FTS sync deletes by rowid; a synthetic
UUID PK would add cost to the hot path for no benefit.
