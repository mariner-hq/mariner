# Task Queue

## Active

## Backlog

## MAR-025: Playback resume state

### Context

Pulled forward from its original position (old MAR-024, "renamed to new
MAR-025") because every streaming task from here on (MAR-027 onward)
needs somewhere to record "where did this user leave off," and the
player UI mockups already assume a continue-watching surface. Building
it now, before streaming exists, means the streaming tasks can write to
a table that's already designed instead of bolting state on after the
fact.

### Description

1. New `playback_state` table: `user_id`, `media_item_id`,
   `position_seconds`, `duration_seconds`, `updated_at`, `completed`
   (bool). One row per (user, media_item) pair — upsert on every
   position update, not an append-only log.
2. Position-update endpoint intended to be called periodically by the
   player (e.g. every 10s) and on pause/stop — not on every frame.
3. "Continue watching" query: rows where `completed = false` and
   `position_seconds` is above the ignore-floor (see below), ordered by
   `updated_at desc`.
4. "Next up" logic for TV: once an episode is marked `completed`, the
   next episode in the same season (falling back to next season) becomes
   eligible for a "next up" surface, distinct from continue-watching.
5. Completion threshold logic (see design decisions) that converts a
   position update into `completed = true` and clears it from
   continue-watching.

### Design decisions — stated explicitly

- **Completion threshold: ≥95% of duration marks an item `completed`.**
  Below that it stays "in progress." This mirrors the industry-standard
  convention (credits-skipping) rather than requiring 100%.
- **Ignore-floor: <5% of duration does not create a resume row at all.**
  Prevents accidental brief opens from cluttering continue-watching.
- **FK behavior: CASCADE on both `user_id` and `media_item_id`.**
  Playback position has no independent identity worth preserving once
  the user or the item is gone — same reasoning as MAR-022's favorites,
  explicitly the opposite of collections' RESTRICT (MAR-016).
- **Single-owner default until MAR-034.** Multi-user doesn't exist yet,
  so `user_id` is populated with a single default "owner" account
  created at first run; this table's schema doesn't change when
  MAR-033/034 land, only the number of distinct `user_id` values does.

### Out of scope

- Per-device resume conflict resolution (e.g. resuming on a different
  device than where you paused) — single position wins, no merge logic
- Playback history / analytics beyond the current resume point

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: position update below the 5% floor creates no row,
      a position at/above 95% flips `completed` and the item drops out
      of a continue-watching query, "next up" correctly resolves across
      a season boundary, deleting a `media_item` cascades its
      `playback_state` rows
## MAR-024: Metadata enrichment pipeline

### Context

This is the task that was missing entirely from the original plan — the
thing that actually uses the scanner (MAR-004/005) and the four metadata
providers (MAR-006-010) to turn a freshly-scanned, metadata-less
`media_item` into a fully populated one. Without it, everything built in
MAR-006 through MAR-023 has no caller. This is also where several open
design questions from earlier in the project — provider precedence,
ambiguous-match handling — finally need real answers instead of being
deferred.

### Description

1. **Filename/title parser.** Given a `media_item`'s path, extract a
   searchable query: for movies, a title + optional year (handling
   common conventions like `Movie.Name.2010.1080p.BluRay.x264-GROUP.mkv`
   as well as cleaner names like `Movie Name (2010).mkv`); for TV, a show
   name + season/episode numbers (`Show.Name.S01E02.mkv` and similar);
   for music, artist/album/track hints from path structure where
   available. This is real, nontrivial logic — budget for it accordingly,
   don't treat it as a one-line regex.
2. **NFO-first check.** Before any network call, check for a co-located
   `.nfo` file (MAR-010) and use `import()` if present — zero network
   cost, and respects metadata a user or another tool already curated.
3. **Provider search & match**, using the precedence decided below.
4. **Cache write** via MAR-011's upsert, plus population of every
   related table this task now has available: `tv_shows`/`tv_seasons`
   linkage (MAR-017) or `artists`/`albums` linkage (MAR-018) depending on
   library type, `genres` (MAR-019), cast/crew (MAR-020), and triggering
   MAR-021's technical probe.
5. **Rate-limit-aware orchestration** across a bulk run of potentially
   thousands of items — reuses each provider's own internal pacing
   (MusicBrainz's 1 req/sec in particular), plus an overall queue so a
   full-library enrichment run doesn't hammer TMDb/TVDb concurrently
   either.

### Design decisions — stated explicitly, per request

- **Provider precedence, by library type:**
  - **Movie libraries:** TMDb only for v1. TMDb's movie data is
    authoritative and complete enough that a fallback isn't needed for
    the common case; TVDb also covers movies but isn't necessary here.
  - **TV libraries:** **TVDb first, falling back to TMDb if TVDb has no
    match.** TVDb is TV-specialized with better episode-level
    granularity (it's built around the show/season/episode hierarchy
    MAR-017 now mirrors); TMDb's TV data is real but secondary. This is
    the reverse of what might seem obvious (TMDb was built first, MAR-007
    before MAR-008) — stated explicitly so it doesn't read as an
    oversight.
  - **Music libraries:** MusicBrainz only — it's the only music provider
    that exists, so there's no precedence to decide.
- **Ambiguous matches don't block enrichment.** When a provider's
  `search()` returns multiple plausible results (or raises
  `AmbiguousMatch`), v1 auto-selects the best-ranked result rather than
  stopping — there's no UI yet for a human to disambiguate interactively.
  The selection is recorded with a `needs_review` flag (an additive
  column on `media_metadata` or a small separate table — pick one and
  document it) so a future UI task can surface "confirm this match" to a
  user, rather than silently trusting every auto-pick forever.
- **Enrichment is a distinct operation from scanning, not automatically
  chained to it.** A scan (MAR-004/005) stays fast and local; enrichment
  is network-bound and slow by comparison. This task exposes enrichment
  as its own callable entry point — whether it runs automatically after
  every scan, on a schedule, or only on explicit request is a product/UX
  decision left to whichever future task adds the API trigger for it.
  Don't wire it to auto-run here.

### Out of scope

- Any HTTP endpoint triggering enrichment — a future task decides when/how
- Interactive match disambiguation UI — future, this task only flags for it
- Re-enrichment / refresh-on-schedule policy — explicit re-run only for now

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: filename parser correctly extracts title+year across
      several representative real-world naming conventions (list them
      explicitly in the test names, don't just test one clean case), a
      show filename correctly extracts show name + season + episode, an
      NFO-present item skips the network path entirely (verify via a
      mock provider that asserts it was never called), provider
      precedence is respected for both movie and TV libraries (a test
      forcing a TVDb miss and confirming TMDb gets tried as fallback for
      TV), an ambiguous match is auto-resolved and flagged
      `needs_review` rather than blocking, a full run against a
      MusicBrainz-backed library respects the 1 req/sec pacing (reusing
      the concurrency test pattern from MAR-009's fix), a successful
      match populates every related table (metadata, genre, cast,
      show/season or artist/album linkage, technical probe) in one
      coherent flow
- [ ] `.agents/context.md` updated with the parser's supported filename
      conventions, the provider precedence table above, and the
      `needs_review` flagging mechanism

### Key constraints from existing ADRs

- ADR-005: uses the pluggable provider trait as designed, doesn't
  special-case any one provider's shape into the orchestration logic
- ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-006, MAR-007, MAR-008, MAR-009 (all four providers)
- MAR-010 (NFO-first check)
- MAR-011 (cache write)
- MAR-017, MAR-018 (show/season and artist/album linkage)
- MAR-019, MAR-020 (genre, cast/crew)
- MAR-021 (technical probing)

# Mariner Roadmap — MAR-025 through MAR-038

---, deleting a user cascades theirs
- [ ] `.agents/context.md` updated with the completion/ignore thresholds
      and the CASCADE decision

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-011 (CASCADE here is a deliberate documented
  exception, same pattern as MAR-022), ADR-013, ADR-014

### Dependencies

- MAR-017 (season/episode linkage, for "next up")
- MAR-003 (users table)

---

## MAR-026: Smart playlists

### Context

MAR-016 shipped manual playlists (explicit item lists). This task adds
rule-based playlists that auto-populate from criteria — "Unwatched
movies added in the last 30 days," "All Action genre, sorted by rating."
Distinct data model and evaluation strategy from MAR-016, not an
extension of it.

### Description

1. New `smart_playlists` table: `id`, `user_id`, `name`, `rules` (stored
   as JSON), `sort_order`.
2. Rule schema: a flat list of `{field, operator, value}` clauses,
   evaluated with implicit AND (see design decision below). Fields draw
   from columns already available post-MAR-024: genre, year, rating,
   added-date, watched/unwatched (via MAR-025), library type.
3. Evaluation happens at read-time against the current DB state — a
   smart playlist is a saved query, not a snapshot.
4. Reuses the LIKE-based query infrastructure from MAR-015; no new
   search backend introduced here.

### Design decisions — stated explicitly

- **Dynamic evaluation, not materialized.** A smart playlist always
  reflects current library state on every read. Accepted tradeoff:
  potentially slower reads on large libraries vs. staying in sync
  automatically. Materialization/caching is deferred, not ruled out
  forever.
- **AND-only rule combination for v1.** No OR, no nested groups. If a
  user wants "Action OR Comedy," that's two rules with an
  array-contains-style `value` on the same `field`, not a boolean tree.
  Flagged explicitly so it doesn't read as a missed feature.
- **No dependency on FTS5.** Same deferral as MAR-015 — smart playlist
  filtering uses the existing LIKE-based approach.

### Out of scope

- Nested/boolean rule groups (AND/OR trees)
- Materialized/cached playlist contents
- Sharing a smart playlist's rule definition between users

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a playlist with multiple rules applies them as AND,
      a playlist referencing watched-state reflects a MAR-025 update on
      the very next read (proving it isn't materialized), an
      empty-result playlist (no matches) returns cleanly rather than
      erroring, rule JSON with an unknown field is rejected at
      create-time rather than silently ignored at read-time
- [ ] `.agents/context.md` updated with the supported rule fields/
      operators and the AND-only decision

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-015 (search/query infrastructure)
- MAR-019 (genre), MAR-025 (watched state)

---

## MAR-027: Direct play streaming

### Context

The first streaming task and the highest-risk item pulled forward in
the original re-plan. This is the baseline path: serve the original
file bytes to a client capable of playing the container/codec as-is, no
transcoding involved. Everything in MAR-028 onward exists to handle the
cases where direct play isn't viable.

### Description

1. Streaming endpoint that serves a `media_item`'s file with full HTTP
   `Range` header support — required for seeking and for most players'
   default behavior even on first play.
2. Playback session concept: a lightweight session record tying a
   stream request to a `user_id` + `media_item_id`, used to drive
   MAR-025 position updates from the player.
3. Correct `Content-Type`/`Content-Length` handling per container type,
   sourced from MAR-021's probed technical metadata where available,
   falling back to extension-based guessing if probing hasn't run yet.

### Design decisions — stated explicitly

- **No client-capability negotiation in v1.** Direct play serves raw
  bytes unconditionally; deciding whether a given client CAN actually
  play the container/codec is explicitly deferred to MAR-028, which
  introduces the decision layer. This task does not silently "guess and
  transcode" — it only ever direct-plays.
- **Range support is mandatory, not a stretch goal.** Seeking is
  table-stakes; a partial-content-incapable endpoint is not considered
  a valid v1 for this task.

### Out of scope

- Any transcoding fallback (MAR-028/029)
- Bandwidth-based quality decisions (MAR-032)
- Capability negotiation / client profile matching

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a full-file request returns 200 with correct
      `Content-Length`, a ranged request returns 206 with correct
      `Content-Range`, an out-of-bounds range returns 416, a stream
      request creates/updates a playback session usable by MAR-025,
      content-type resolution falls back correctly when MAR-021 probe
      data is absent
- [ ] `.agents/context.md` updated noting direct-play-only scope and
      where the capability-negotiation seam will live for MAR-028

### Key constraints from existing ADRs

- ADR-002 (Axum/tokio — streaming response body), ADR-006, ADR-013,
  ADR-014

### Dependencies

- MAR-021 (probed technical metadata, best-effort)
- MAR-025 (position updates target this)

---

## MAR-028: Software transcoding (ffmpeg)

### Context

Handles the cases MAR-027 explicitly punts on: a file whose
container/codec the requesting client can't play directly. Introduces
both the ffmpeg-based transcode path and the capability-decision layer
that MAR-027 deferred.

### Description

1. **Client capability profile.** A simple structured descriptor the
   client sends with its stream request (e.g. "supports h264+aac in
   mp4") — not a full negotiation matrix, see design decision below.
2. **Decision layer**: compares the probed source (MAR-021) against the
   client profile; if compatible, delegates to MAR-027's direct-play
   path; if not, routes to transcoding.
3. **ffmpeg subprocess invocation**: spawns `ffmpeg` as an external
   process, streams its stdout back as the HTTP response body, handles
   process lifecycle (kill on client disconnect, no orphaned processes).
4. Real-time transcode only in this task — output is streamed as it's
   produced, no wait-for-complete-file behavior.

### Design decisions — stated explicitly

- **Client capability profile is a simple flat descriptor, not a full
  negotiation matrix.** v1 asks "what one container+codec combo do you
  want," not "here's everything I support, pick the best." Simpler
  clients (and simpler code) at the cost of not always picking the
  theoretically optimal path — acceptable for v1.
- **ffmpeg is an external subprocess dependency**, invoked directly;
  per ADR-012, in-code comments describe *what* the call does
  functionally rather than naming the tool, but the actual
  implementation obviously shells out to it — ADR-012 governs comments,
  not implementation choices.
- **Process-per-request, no pooling in v1.** Each transcode session gets
  its own ffmpeg process; process-pool/reuse is a possible future
  optimization, not attempted here.

### Out of scope

- Hardware acceleration (MAR-029)
- Adaptive bitrate / segmented output (MAR-032) — this task is
  single-rendition, continuous-stream only
- Full capability negotiation matrices

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a compatible client profile routes to direct play
      (delegates to MAR-027, doesn't spawn ffmpeg), an incompatible
      profile routes to transcoding, client disconnect mid-stream
      terminates the ffmpeg process (no orphan), ffmpeg failure (bad
      input, missing codec) surfaces as a mapped API error rather than
      a hung request
- [ ] `.agents/context.md` updated with the capability-profile schema and
      the direct-play-vs-transcode decision logic

### Key constraints from existing ADRs

- ADR-002, ADR-006 (subprocess failures mapped through the same error
  handling as everything else, no unwrap on process spawn), ADR-012,
  ADR-013, ADR-014

### Dependencies

- MAR-021 (source technical metadata)
- MAR-027 (direct-play delegation target)

---

## MAR-029: Hardware transcoding (NVENC)

### Context

GPU-accelerated transcoding as an upgrade path over MAR-028's
CPU-based ffmpeg transcoding, motivated by the user's RTX 5090 making
NVENC a practical option worth building for.

### Description

1. Runtime detection of NVENC availability via ffmpeg's own
   encoder-listing at server startup (not per-request probing).
2. Alternate ffmpeg invocation path using `-c:v h264_nvenc` (or
   equivalent) in place of the software encoder, reusing the same
   subprocess-lifecycle and streaming-response plumbing built in
   MAR-028.
3. Fallback behavior: if NVENC is unavailable at startup, or a
   hardware-path transcode fails at runtime, falls back to MAR-028's
   software path rather than failing the request outright.

### Design decisions — stated explicitly

- **Startup-time detection, not per-request.** Whether hardware
  transcoding is available is treated as a server capability, checked
  once and cached, not re-probed on every stream request.
- **Software transcoding remains the default/fallback**, not replaced.
  Hardware is an opt-in-by-availability upgrade; if it's unavailable or
  errors, the system degrades to MAR-028 rather than surfacing an error
  to the user.
- **NVENC only in v1 — no AMD (AMF) or Intel (QuickSync) support.**
  Explicitly flagged as a scope limitation rather than something
  silently unhandled, given the reference hardware is an NVIDIA GPU.

### Out of scope

- AMD/Intel hardware encoders
- Hardware-accelerated decoding (only encode path covered here)
- Per-request hardware-vs-software preference override by the client

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: NVENC-available startup state routes transcode
      requests to the hardware path, NVENC-unavailable startup state
      routes to MAR-028's software path automatically, a simulated
      runtime hardware-path failure falls back to software rather than
      erroring the request
- [ ] `.agents/context.md` updated noting NVENC-only scope and the
      fallback-to-software behavior

### Key constraints from existing ADRs

- ADR-002, ADR-006, ADR-012, ADR-013, ADR-014

### Dependencies

- MAR-028 (subprocess plumbing and fallback target)

---

## MAR-030: Subtitle extraction

### Context

First of two subtitle tasks. This one is purely about getting subtitle
tracks — embedded in the media container or sitting alongside it as
sidecar files — into a queryable, servable form. Rendering format
conversion is MAR-031's job.

### Description

1. **Embedded track discovery** via ffprobe: enumerate subtitle streams
   in a container (language, codec/format, forced/default flags).
2. **Sidecar file discovery**: co-located `.srt`/`.ass`/`.vtt` files
   matching the media filename (including simple language-suffix
   conventions like `Movie.en.srt`).
3. New `subtitles` table: `media_item_id`, `language`, `format`,
   `source` (embedded vs external), `forced`, `default`, plus a
   reference to the extracted/original file location.
4. Actual byte extraction of an embedded track to a standalone file
   happens on first request for that track, not during scan/enrichment.

### Design decisions — stated explicitly

- **On-demand extraction, cached after first use** — not part of
  scanning (MAR-004/005) or enrichment (MAR-024). This is the same
  reasoning as MAR-021's probe being kept out of the scan path: keeps
  the scan-speed benchmark meaningful, and most embedded tracks are
  never actually requested by a given user.
- **Sidecar language-suffix parsing is best-effort**, not a full BCP-47
  parser — common two/three-letter codes handled, anything unrecognized
  is stored with a `null`/`unknown` language rather than guessed at.

### Out of scope

- Format conversion (MAR-031)
- Subtitle search/download from external providers (OpenSubtitles etc.)
  — not in scope for this project at all currently

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: embedded-track discovery correctly enumerates
      multiple subtitle streams with language/flags, sidecar discovery
      matches common filename conventions, an unrecognized sidecar
      suffix stores as unknown-language rather than erroring, extraction
      is skipped on a second request for an already-extracted track
      (cache hit verified via a mock that asserts ffmpeg wasn't
      invoked twice)
- [ ] `.agents/context.md` updated with supported sidecar naming
      conventions and the on-demand-extraction decision

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-012, ADR-013, ADR-014

### Dependencies

- MAR-021 (ffprobe usage pattern this reuses)

---

## MAR-031: Subtitle WebVTT

### Context

Browsers play subtitles natively only in WebVTT. This task converts
whatever MAR-030 extracted (SRT, ASS, or an already-VTT sidecar) into
WebVTT on demand for web playback.

### Description

1. Conversion path via ffmpeg for SRT→VTT and ASS→VTT.
2. Pass-through (no conversion) when the source is already VTT.
3. Cache the converted output the same way MAR-030 caches extraction —
   convert once, serve the cached file thereafter.
4. Endpoint to serve the VTT track for a given `media_item_id` +
   `subtitles` row, for direct use in an HTML5 `<track>` element.

### Design decisions — stated explicitly

- **ASS styling may be lossy-converted.** Positioning, colors, and
  other ASS-specific styling are not guaranteed to survive conversion
  to plain WebVTT cues — flagged explicitly as a known v1 limitation
  rather than something to silently attempt and hope works.
- **Conversion cache follows the same on-demand-then-cache pattern as
  MAR-030's extraction** — no format conversion happens until a client
  actually requests the VTT version.

### Out of scope

- Preserving ASS advanced styling/positioning in the converted output
- Subtitle burn-in (rendering subtitles into the video stream itself)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: SRT source converts to valid VTT, already-VTT source
      is served without invoking ffmpeg, a converted track is cached
      and not re-converted on a second request, an ASS source with
      styling converts without erroring (content correctness, not
      styling fidelity, is what's asserted)
- [ ] `.agents/context.md` updated noting the ASS-styling limitation

### Key constraints from existing ADRs

- ADR-006, ADR-012, ADR-013, ADR-014

### Dependencies

- MAR-030 (subtitle discovery/extraction)

---

## MAR-032: Adaptive bitrate / HLS

### Context

The most complex streaming task: packages transcoded output as HLS
(segmented `.m3u8` + `.ts`/`.m4s` segments) so clients can adapt quality
to available bandwidth, rather than a single fixed-quality continuous
stream.

### Description

1. Segment generation via ffmpeg, producing an `.m3u8` manifest plus
   media segments for each rendition.
2. Multiple quality renditions per source, packaged together as a
   master playlist referencing each variant playlist.
3. Reuses MAR-028/MAR-029's transcode paths (software or hardware) to
   actually produce each rendition's video stream — this task adds the
   segmenting/manifest layer on top, it doesn't reimplement encoding.
4. Segment lifecycle management: cleanup of segments/manifests once a
   playback session ends or times out, to avoid unbounded disk growth
   from abandoned sessions.

### Design decisions — stated explicitly

- **Fixed rendition ladder, not per-client dynamic ladder.** v1 ships a
  small fixed set of quality tiers (e.g. 1080p/720p/480p) generated the
  same way for every session, rather than computing a custom ladder per
  client/source. Consistent with the project's direct-play-first,
  keep-it-simple philosophy — a dynamic ladder is a possible future
  task, not attempted here.
- **Segment TTL / cleanup on session end or idle timeout**, explicitly
  designed rather than left to accumulate — ties into ADR-011's
  human-in-the-loop spirit even though this is disk cleanup, not DB
  deletion: the cleanup policy is a stated design choice, not a
  silent/implicit background job with unclear triggers.

### Out of scope

- Per-client dynamic rendition-ladder computation
- Audio-only or multi-audio-track adaptive streams
- Live/DVR-style streaming (this is on-demand HLS only)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a session produces a valid master playlist
      referencing all fixed-tier variant playlists, segments generate
      correctly for at least two tiers, an idle/ended session's
      segments are cleaned up per the stated TTL policy (verified by
      asserting file removal, not just that a cleanup function was
      called)
- [ ] `.agents/context.md` updated with the fixed rendition ladder
      values and the segment cleanup policy

### Key constraints from existing ADRs

- ADR-002, ADR-006, ADR-011 (cleanup policy stated explicitly), ADR-012,
  ADR-013, ADR-014

### Dependencies

- MAR-028, MAR-029 (rendition encoding)

---

## MAR-033: Auth

### Context

Nothing in the project has required a login yet — everything so far
assumes a single implicit owner. This task introduces real
authentication as the foundation MAR-034 (multi-user) builds on.

### Description

1. `users` table already exists (MAR-003); this task adds password
   storage (hashed, never plaintext) and credential verification.
2. Session-based auth: server-issued session token on successful login,
   stored server-side (SQLite-backed session table), validated per
   request via middleware.
3. First-run setup flow: when no users exist yet, the API allows
   creation of exactly one initial admin account, then closes that
   open-registration path.
4. Login/logout endpoints; session expiry/renewal policy.

### Design decisions — stated explicitly

- **Server-side sessions, not stateless JWT.** Mariner is a self-hosted,
  typically single-instance server — there's no multi-server-cluster
  need that JWT's statelessness would solve, and server-side sessions
  are simpler to revoke/audit. Explicitly the simpler choice over the
  "more scalable" one, because the scale doesn't apply here.
- **Password hashing via a modern algorithm (argon2)** — not a
  bring-your-own-crypto shortcut, and not deferred as "we'll add real
  hashing later."
- **First-run-only open registration.** Exactly one account can be
  created without an existing authenticated admin session; every
  subsequent user creation requires MAR-034's admin-invite flow. This
  closes the obvious "anyone can just create an account" gap on a
  server exposed via MAR-036.

### Out of scope

- OAuth/SSO/external identity providers
- Password reset flows (no email delivery infrastructure exists yet)
- Multi-user account management itself (MAR-034)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: first-run creates exactly one account and then
      rejects further unauthenticated registration attempts, correct
      credentials issue a valid session, incorrect credentials are
      rejected without leaking whether the username exists, an expired
      session is rejected by the auth middleware, passwords are never
      retrievable in plaintext from storage
- [ ] `.agents/context.md` updated with the session-vs-JWT decision and
      the first-run registration behavior

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-003 (users table)

---

## MAR-034: Multi-user

### Context

Builds directly on MAR-033. Introduces real multiple accounts with
distinct roles, replacing the single-implicit-owner assumption that
MAR-025's `playback_state` (and everything since) was built against.

### Description

1. Admin-invite flow for creating additional accounts (closing the
   first-run-only gap from MAR-033).
2. Role distinction: **admin** vs **standard user** — admins can manage
   libraries and other user accounts, standard users cannot.
3. Per-user library access: which libraries a given account can see/
   browse, not just per-user watch state (which already worked per-user
   since MAR-025's schema always had `user_id`).
4. Retrofitting: confirms every table with a `user_id` column
   (`playback_state`, `smart_playlists`) behaves correctly once more
   than one real account exists — this is largely a validation pass on
   already-correct schemas rather than new schema design.

### Design decisions — stated explicitly

- **Two roles only: admin and standard user.** No granular per-permission
  system (e.g. "can manage libraries but not users") in v1 — flagged
  explicitly as a simplification rather than an oversight.
- **Library access is allow-list based per user**, defaulting new
  non-admin accounts to no libraries until an admin grants access,
  rather than defaulting to all-libraries-visible.

### Out of scope

- Granular/custom permission systems beyond the two-role model
- Per-user storage quotas or resource limits

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: an admin can create a standard-user account, a
      standard user cannot create accounts or manage libraries (403,
      not a silent no-op), a new standard user sees zero libraries until
      granted access, MAR-025 playback state and MAR-026 smart
      playlists remain correctly isolated per user once a second real
      account exists
- [ ] `.agents/context.md` updated with the two-role model and the
      default-deny library access decision

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-033 (auth foundation)
- MAR-025, MAR-026 (existing per-user tables being validated)

---

## MAR-035: Parental controls

### Context

Uses the content rating field introduced back in MAR-023, now that
MAR-034 provides real per-user accounts to attach a restriction to.

### Description

1. Per-user maximum-allowed-rating setting (references MAR-023's
   free-text rating field), set by an admin on a standard user's
   account.
2. Enforcement point: restricted content is filtered out of browse,
   search (MAR-015), and smart-playlist (MAR-026) results at the query
   layer — not hidden client-side only.
3. PIN-gated override: a short numeric PIN (separate from the account
   password) that temporarily lifts the restriction for the current
   session, for the "parent wants to let the kid watch one specific
   thing" case.

### Design decisions — stated explicitly

- **Enforced at the API query layer, not the UI.** A restricted item
  never appears in any API response the restricted account is entitled
  to — a determined user hitting the API directly gets the same
  filtering as the UI. This was stated explicitly because a UI-only
  restriction would be trivially bypassable and isn't considered
  acceptable for this feature's purpose.
- **PIN override is session-scoped and temporary**, not a permanent
  setting change — it doesn't alter the user's stored max-rating, it
  bypasses the filter for the remainder of the current session only.

### Out of scope

- Fine-grained content warnings/tags beyond the single rating field
- Time-of-day / schedule-based restrictions

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a restricted-rating item is absent from a restricted
      user's browse results, the same item is absent from that user's
      search and smart-playlist results (confirms query-layer
      enforcement across all three surfaces, not just one), correct
      PIN entry lifts the restriction for the session, an incorrect PIN
      does not lift it, the restriction returns on a new session after
      PIN-override expiry
- [ ] `.agents/context.md` updated with the query-layer enforcement
      decision and PIN-override scoping

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-023 (content rating field)
- MAR-034 (per-user accounts)
- MAR-015, MAR-026 (surfaces requiring filtering)

---

## MAR-036: Remote access

### Context

Makes the server reachable outside the local network. Deliberately
scoped modestly rather than attempting a full built-in relay/tunnel
service.

### Description

1. TLS support for the API/streaming endpoints (certificate
   configuration, not certificate issuance/renewal automation).
2. Documented reverse-proxy configuration patterns (e.g. nginx, Caddy)
   for exposing the server safely — shipped as documentation/example
   config, not as code the server runs itself.
3. Any server-side changes needed to play correctly behind a reverse
   proxy (correct handling of forwarded headers, etc.).

### Design decisions — stated explicitly

- **No built-in relay/tunnel service in v1.** A Plex-Relay- or
  Tailscale-style always-available remote-access feature is explicitly
  out of scope — that's a materially bigger undertaking (NAT traversal,
  relay infrastructure) than a self-hosted single-server project
  currently warrants. v1 remote access means "you point a reverse proxy
  at it," documented well, not "it just works from anywhere with zero
  configuration."
- **TLS termination can happen at the reverse proxy or the server
  itself** — both are supported/documented, neither is mandated.

### Out of scope

- Built-in relay/tunnel/NAT-traversal service
- Automated certificate issuance (e.g. ACME/Let's Encrypt integration)
- Dynamic DNS integration

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: server correctly serves over TLS when configured
      with a certificate, forwarded-header handling correctly resolves
      client IP/scheme when behind a documented reverse-proxy config
      (tested via simulated forwarded headers)
- [ ] `.agents/context.md` updated with the explicit non-goal (no
      built-in relay) and links to the documented reverse-proxy configs
- [ ] Reverse-proxy example configs (nginx, Caddy) committed alongside
      the docs, not just described in prose

### Key constraints from existing ADRs

- ADR-002, ADR-006, ADR-013, ADR-014

### Dependencies

- MAR-033 (auth should exist before exposing the server externally)

---

## MAR-037: Guest sharing

### Context

A lighter-weight sharing mechanism than full multi-user accounts
(MAR-034) — letting an admin share a specific library or item with
someone who doesn't get a real account.

### Description

1. Signed, time-limited share tokens scoped to a specific library or
   individual `media_item`, generated by an admin.
2. Guest access endpoint: a token grants read/stream access to exactly
   what it's scoped to, nothing else — no browsing outside the shared
   scope.
3. Optional expiry on each token; admin can revoke a token before its
   natural expiry.

### Design decisions — stated explicitly

- **Token-scoped access, not a guest "account."** A share token is not
  a lightweight user row — it carries its own scope (library or item)
  and expiry directly, distinct from MAR-034's account model. No
  `playback_state`, `smart_playlists`, or other per-user tables apply
  to guest access.
- **Revocable independent of expiry.** An admin can invalidate a token
  immediately, not just wait for it to expire — required for the
  "oops, shared the wrong thing" case.
- **Scope is exactly one library or one item per token**, not an
  arbitrary multi-item selection — keeps the token model simple; an
  admin wanting to share several things issues several tokens.

### Out of scope

- Guest accounts with persistent state (that's MAR-034's territory)
- Arbitrary multi-item/multi-library scope on a single token
- Guest-initiated actions beyond browse/stream (no favoriting, no
  playlist creation, etc.)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a valid token grants access only to its scoped
      library/item and nothing else, an expired token is rejected, a
      revoked-but-not-yet-expired token is rejected immediately after
      revocation, a token scoped to a single item cannot be used to
      browse the containing library
- [ ] `.agents/context.md` updated with the token scope model and the
      revocation-vs-expiry distinction

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-034 (admin role, to gate who can issue tokens)

---

## MAR-038: Metadata provider gateway

### Context

MAR-024 hardcoded provider precedence into
`EnrichmentService::search_and_fetch` (Movie=TMDb, TV=TVDb→TMDb fallback on
NotFound only, Music=MusicBrainz). The provider research
(`docs/metadata-provider.md`, Decisions 2026-08-01 — approved by the
maintainer) concluded that every future provider takes one of three shapes
(match / field-enricher / artwork), that keyless providers should ship by
default for a Jellyfin-like "just works" experience, and that bundled/shared
API keys are rejected on legal grounds. This task replaces the hardcoded
precedence with a configurable, per-library-type gateway and ships the first
keyless providers.

### Description

1. **Gateway replaces hardcoded precedence.** Add a configurable ordered
   provider list per library type; enrichment walks the list until a match
   provider succeeds, then runs field-enrichers and (future) artwork
   fetchers. Defaults reproduce MAR-024's behavior exactly, so existing
   installs see no regression.
2. **Three provider kinds, never one flat queue** (research doc §1):
   - **Match providers** (`search` → id → `fetch_details`): first successful
     match wins; fall through to the next provider on `NotFound`/empty only
     — never on `ProviderFailure`/`RateLimited` (preserve MAR-024's tested
     semantics).
   - **Field-enrichers** (given a matched item, add fields like overview,
     ratings, tags): always run, merge — must not clobber match-provider
     fields. Likely a sibling trait to `MetadataProvider`, whose
     search/fetch shape does not fit this concept.
   - **Artwork fetchers** (images for a known item): separate future path.
     Design the seam now; do not force into `MetadataProvider`.
3. **Config.** Per-library-type provider order and optional per-provider
   user keys, through the existing layering (env var → file → default).
   Follow the `AGENTS.md` config-field checklist (TOML placement,
   `MARINER_ENV_VARS`, `test_example_toml_structure`, `mariner.toml.example`
   sync).
4. **First keyless providers** (research doc §2, recommendation matrix):
   - **iTunes Search API** — music (album/artist/track + artwork); no key,
     no registration, no documented rate limit.
   - **Wikipedia / Wikidata** — multilingual overview fallback for titles
     TMDb/TVDb miss (e.g. Arabic libraries); no key; mandatory descriptive
     User-Agent; WDQS 60 s query deadline / max 5 parallel queries per IP.
5. **Rate-limit pacing per provider.** Extend the MusicBrainz `pace_request`
   pattern (1 req/s hard) to TMDb (~40 req/s soft ceiling) and TVDb, and add
   pacing per each new provider's verified limits (see `docs/benchmarks.md`
   note: the recorded live run exceeded TMDb's ceiling).
6. **Docs sync** (ADR-012): `docs/architecture.md` (precedence paragraph
   replaced by the gateway), `docs/metadata-provider.md` (mark shipped
   providers), `.agents/context.md`, and `docs/benchmarks.md` if the bench
   wiring changes.

### Design decisions — stated explicitly

- **Per-library-type order is config, not code.** Default order matches
  MAR-024 today (Movie=[tmdb], TV=[tvdb, tmdb], Music=[musicbrainz, itunes]);
  users can reorder or add providers without a code change.
- **Fall-through on `NotFound`/empty only.** `ProviderFailure`/
  `RateLimited` abort the item (recorded as failed), never silently try the
  next provider — prevents double-counting transient failures as "misses"
  and preserves the tested MAR-024 behavior.
- **Field-enrichers merge, they don't replace.** A Wikipedia overview fills
  `overview` only when the match provider returned none; it never overwrites
  title/year/cast/crew from the match provider.
- **Keyless-first, no bundled keys** (research doc §3–§4). Keys are
  per-developer by contract; one shared key is a shared rate-limit pool and
  a single point of failure. TMDb bundled-fallback is explicitly out of
  scope pending legal review.
- **Artwork fetchers get their own seam now** — fitting them into
  `MetadataProvider` would break ADR-005's trait shape (research doc,
  Artwork section).
- **Pacing lives in the provider, serialization in the queue** — same split
  as MAR-024: providers pace their own requests; `EnrichmentQueue` keeps the
  global concurrency cap.

### Out of scope

- Bundled/shared keys of any kind, including TMDb bundled-fallback (needs
  legal review first — research doc §4)
- Implementing artwork fetchers — only the trait/path separation
- New library types (anime, books, games) and their providers
- Interactive match-disambiguation UI (deferred by MAR-024)
- Re-enrichment scheduling / auto-trigger (still a distinct future task)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: per-library-type precedence follows the configured order
      (a custom order is respected), fall-through happens on `NotFound`/
      empty only — not on `ProviderFailure`/`RateLimited` (MAR-024's test
      preserved), a field-enricher adds `overview` without clobbering
      match-provider fields, user-key override precedence (env > file >
      default), iTunes search/fetch happy path via wiremock, Wikipedia
      overview fallback fills a gap TMDb leaves empty, each new provider's
      pacing is respected (concurrency test pattern from MAR-009's fix)
- [ ] Config: `test_example_toml_structure` covers the new fields;
      `MARINER_ENV_VARS` includes every new env var; `mariner.toml.example`
      reflects every field (AGENTS.md config-field checklist)
- [ ] Existing installs without the new config keys behave exactly as before
      (gateway falls back to MAR-024 defaults)
- [ ] `.agents/context.md` updated; `docs/architecture.md` precedence
      paragraph replaced by the gateway; `docs/metadata-provider.md`
      recommendation matrix updated to "shipped"

### Key constraints from existing ADRs

- ADR-005 (pluggable provider trait — gateway must stay additive; propose an
  ADR amendment codifying the three-kind split)
- ADR-006, ADR-013, ADR-014, ADR-016
- ADR-012 (doc sync — each config/architecture change above has a doc
  checklist item)

### Dependencies

- MAR-024 (enrichment pipeline + the precedence semantics being replaced)
- MAR-002 (config layering: env var → file → default)
- `docs/metadata-provider.md` (verified provider facts, limits, doc URLs)
- MAR-007/008/009 wiremock test pattern for provider tests

---

- MAR-048: Web UI — library browsing
- MAR-049: Web UI — playback
- MAR-050: Web UI — admin/settings
- MAR-051: Public API documentation for third-party clients
- MAR-052: Chromecast casting support
- MAR-053: Docker packaging
- MAR-054: Single-binary build pipeline
- MAR-055: Donation/support page setup
- MAR-056: Contribution guidelines + open source licensing setup
- MAR-057: Benchmark suite (scan speed, idle RAM) vs Jellyfin

## Done
- MAR-001: Project scaffolding and repo structure
- MAR-002: Core configuration system
- MAR-003: SQLite schema design (media, users, libraries)
- MAR-003-1: Codify repository-pattern convention (ADR-014)
- MAR-004: File system scanner
- MAR-005: File change detection / incremental rescans
- MAR-006: Metadata provider interface (pluggable agents)
- MAR-007: TMDb integration
- MAR-008: TVDb integration
- MAR-009: MusicBrainz integration
- MAR-010: NFO file import/export
- MAR-011: Local metadata cache layer (upsert + optional find)
- MAR-012: Manual metadata override/editing (apply_override, clear_override, effective_metadata)
- MAR-013: API scaffolding (Axum, health, OpenAPI)
- MAR-014: Library browsing endpoints (list, detail, paginated items)
- MAR-015: Search endpoints (title substring search)
- MAR-016: Collections and playlists
- MAR-017: TV show/season data model
- MAR-018: Music artist/album data model
- MAR-019: Genre taxonomy data model
- MAR-020: Cast & crew data model
- MAR-021: Probed technical/stream metadata (ffprobe)
- MAR-022: Favorites / watchlist
- MAR-023: Content rating field
- MAR-024: Metadata enrichment pipeline
