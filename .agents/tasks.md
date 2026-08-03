# Task Queue

## Active

## Backlog

## MAR-038: Public API documentation for third-party clients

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

## MAR-038: Public API documentation for third-party clients

### Context

The API already self-documents at `/api/v1/openapi.json` via utoipa
(MAR-013), and every route module's `#[utoipa::path]` annotation is kept
in lockstep with the actual router by the sub-router convention (§6 of
the API roadmap doc) — a conflict panics at startup, so the served route
and documented route can never drift. This task is not "write API docs
from scratch," it's "make the docs that already exist correct, complete,
and usable by someone building a third-party client (mobile app, TV app,
alternate frontend) who has never seen the codebase."

### Description

1. **Audit generated OpenAPI output against the actual API roadmap doc**
   — every ✅ shipped endpoint in `api-endpoint-roadmap.md` must have a
   correct, non-placeholder utoipa annotation (real example values, real
   error responses, not auto-generated stubs).
2. **Auth flow documentation** — since MAR-032/033 shipped session-based
   auth, document the actual login/session lifecycle a third-party client
   needs to implement (cookie handling, session expiry behavior, the
   403-vs-401 distinction).
3. **Pagination convention documented once, centrally** — point to the
   shared `PaginationParams` behavior (`routes/pagination.rs`) rather than
   re-explaining it per endpoint.
4. **A getting-started guide** outside the raw OpenAPI spec: "here's how
   to list libraries, browse an item, and get a stream URL" as a worked
   example, since raw OpenAPI JSON alone is a poor onboarding experience
   for someone who just wants to build a client.
5. **Versioning stance documented explicitly** — what "v1" in `/api/v1`
   commits to for third-party clients (are additive changes allowed
   without a version bump? is anything guaranteed stable?).

### Design decisions — stated explicitly

- **No separate hand-maintained API doc site.** The Scalar UI already
  served at `/docs` (MAR-013) plus the getting-started guide are the
  entire public-facing surface — a hand-maintained doc site would drift
  from the router the same way the old pre-sub-router setup could have;
  the whole point of the §6 convention is a single source of truth.
- **Versioning: additive-only within v1.** New fields/endpoints may be
  added without a version bump; removing or changing the meaning of an
  existing field is a breaking change requiring a new version prefix.
  Stated explicitly so third-party client authors know what's safe to
  assume won't change under them.

### Out of scope

- SDK/client-library generation for any specific language
- A hosted, separately-deployed documentation website
- Deprecation/sunset tooling for future v2

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Every shipped endpoint in the API roadmap doc has a non-stub utoipa
      annotation verified by manual review against `/api/v1/openapi.json`
- [ ] Auth flow and pagination convention each documented once, linked
      from every relevant endpoint rather than duplicated
- [ ] Getting-started guide committed, walking a cold-start third-party
      client through list → browse → stream
- [ ] `.agents/context.md` updated with the additive-only versioning
      stance

### Key constraints from existing ADRs

- ADR-017 (response DTOs), ADR-012 (doc sync)

### Dependencies

- MAR-013 (OpenAPI/Scalar scaffolding)
- Every shipped route module (§1–2.10 of the API roadmap doc)

---

## MAR-039: Docker packaging

### Context

The first of two "get Mariner onto someone's machine" tasks (MAR-040 is
the alternative single-binary path). Docker is the most common
self-hoster deployment target — the remote-access doc already assumes
Docker as a common case (`trusted_proxies` default guidance for Docker's
bridge-network gateway IP).

### Description

1. Multi-stage Dockerfile: Rust build stage producing the release binary,
   minimal runtime stage (distroless or slim base) — the whole point of a
   Rust binary's small footprint is undermined by shipping a bloated image
   on top of it.
2. Correctly bundle the runtime dependency this project actually has on
   `ffmpeg`/`ffprobe` (MAR-021, MAR-028/029/030) — these are external
   binaries the container must include, not assume are present on the
   host.
3. Volume mount conventions documented: media library paths, the SQLite
   DB file location, the subtitle/HLS segment cache directories
   (`subtitles.cache_dir` from MAR-030, HLS TTL cleanup dir from MAR-031).
4. Environment variable configuration surface matches the existing
   config layering (env var → file → default, MAR-002) — no
   Docker-specific config mechanism invented separately.
5. `docker-compose.yml` example reflecting the remote-access doc's Docker
   guidance (bridge network gateway `trusted_proxies` value).

### Design decisions — stated explicitly

- **Runtime image bundles ffmpeg/ffprobe**, not left to the host or a
  separate sidecar container. Given hardware transcoding (MAR-029)
  depends on NVENC, the image must document (not silently fail on) the
  NVIDIA Container Toolkit requirement for GPU passthrough — flagged
  explicitly rather than left as a support-forum mystery.
- **No image variant matrix in v1.** One image with software transcoding
  always available, hardware transcoding opt-in via GPU passthrough at
  runtime (consistent with MAR-029's startup-detection design) — not
  separate `-nvenc` / `-cpu` image tags to maintain.

### Out of scope

- Kubernetes manifests / Helm charts
- Multi-arch (ARM) builds — tracked separately if pursued
- AMD/Intel GPU passthrough variants (consistent with MAR-029's
  NVENC-only v1 scope)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Built image runs the full test suite's real-world equivalent: scan
      a mounted volume, enrich, stream a file, all inside the container
- [ ] Image size is verified reasonable relative to the bundled ffmpeg
      dependency (documented, not just "small" asserted)
- [ ] `docker-compose.yml` example matches the remote-access doc's
      Docker `trusted_proxies` guidance exactly
- [ ] `.agents/context.md` updated with the volume-mount conventions and
      the GPU-passthrough requirement for hardware transcoding

### Key constraints from existing ADRs

- ADR-002, ADR-006, ADR-012 (doc sync with remote-access.md)

### Dependencies

- MAR-002 (config layering)
- MAR-028/029 (ffmpeg/NVENC runtime requirements)
- MAR-035 (remote access — `trusted_proxies` Docker guidance already
  written)

---

## MAR-040: Single-binary build pipeline

### Context

The alternative deployment path to MAR-039 — for self-hosters who want
"download one file, run it" without Docker. This is where Rust's
single-static-binary advantage (flagged back when comparing structural
advantages against Jellyfin's .NET runtime) becomes a real, shippable
thing rather than a talking point.

### Description

1. Release build pipeline producing statically-linked binaries (musl
   target where feasible) per supported OS/architecture.
2. Bundling strategy for the `ffmpeg`/`ffprobe` runtime dependency, since
   unlike Docker, there's no container to bundle them into — either
   documented as a required separate install, or a "batteries included"
   variant that vendors static ffmpeg builds. This decision has real
   binary-size and licensing implications (ffmpeg's LGPL/GPL build
   variants) and needs to be made explicitly, not discovered later.
3. Versioned release artifact naming and a release-notes/changelog
   generation step tied into MAR-100 (roadmap/changelog screen)'s data
   source, if that lands first.
4. Checksums/signing for release artifacts.

### Design decisions — stated explicitly

- **ffmpeg is a documented required separate install for the single-binary
  path, not vendored.** Vendoring static ffmpeg builds means either
  shipping GPL-licensed binaries (incompatible with Mariner's MIT/Apache-
  2.0 dual license for the bundle as a whole, per MAR-042's licensing
  setup) or maintaining a custom LGPL-only ffmpeg build — both are
  real ongoing maintenance costs. Docker (MAR-039) remains the
  "batteries included" path; single-binary is the "you manage your own
  system dependencies" path. Stated explicitly so it's a deliberate
  split, not an oversight discovered when someone's binary can't
  transcode.
- **musl static linking where the target supports it**, for true
  zero-runtime-dependency portability on the Rust side specifically
  (this doesn't cover ffmpeg, per the above).

### Out of scope

- Vendoring/statically linking ffmpeg itself
- Auto-update mechanism for the running binary
- Package manager distribution (apt/homebrew/etc.) — future task if
  pursued

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Release pipeline produces a working binary per target platform,
      smoke-tested by actually running it (scan + serve `/health`)
- [ ] Missing-ffmpeg case produces the plain-language error message
      convention (MAR-052), not a raw panic or cryptic subprocess failure
- [ ] Release artifacts include checksums
- [ ] `.agents/context.md` updated with the ffmpeg-not-vendored decision
      and its licensing rationale

### Key constraints from existing ADRs

- ADR-006, ADR-012, ADR-013

### Dependencies

- MAR-028 (ffmpeg subprocess invocation — the thing that fails cleanly
  if ffmpeg is missing)
- MAR-042 (licensing setup — the MIT/Apache-2.0 bundle constraint)

---

## MAR-041: Donation/support page setup

### Context

Consistent with the project's "no paywalled features ever" stance —
donations fund the project without gating any functionality behind them.
This is a small, standalone task.

### Description

1. A simple donation/support page (static content, likely folded into
   the eventual web UI's about/settings area, or a standalone page
   pre-Web-UI).
2. Links to whichever donation platform(s) are chosen (GitHub Sponsors,
   Open Collective, Ko-fi, etc. — platform choice is a product decision
   outside this task's scope to make on the user's behalf).
3. Clear, explicit statement on the page itself that donations never
   unlock features — consistent with, and reinforcing, the project's
   stated positioning against Plex Pass-gated features.

### Design decisions — stated explicitly

- **No in-app payment processing.** Links out to external donation
  platforms only — Mariner never handles payment data directly. This
  keeps PCI/compliance scope at zero and is consistent with a
  self-hosted project having no reason to touch financial data.
- **The "donations never gate features" statement is explicit copy on
  the page**, not just an implicit policy — stated as a trust-building
  signal, not left for users to infer.

### Out of scope

- In-app payment processing of any kind
- Donor recognition/perks systems
- Choosing the specific donation platform(s) — a product decision, not
  an engineering one

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes (if implemented as a served
      route rather than pure static content)
- [ ] Page renders correctly and links resolve
- [ ] Explicit "no paywalled features" statement present on the page
- [ ] `.agents/context.md` updated noting where the page lives (standalone
      vs. folded into MAR-074's web UI)

### Key constraints from existing ADRs

- None beyond general doc-sync (ADR-012) if content changes later

### Dependencies

- None (can ship before or independent of MAR-074's web UI)

---

## MAR-042: Contribution guidelines + open source licensing setup

### Context

The project is dual-licensed MIT/Apache-2.0 (noted in the tech-stack
conventions) but that needs to actually be codified in the repo, and a
solo project accepting outside contributions for the first time needs
guardrails written down before the first external PR arrives, not
improvised in the moment.

### Description

1. `LICENSE-MIT` and `LICENSE-APACHE` files at the repo root, with the
   dual-license statement correctly reflected in `Cargo.toml`
   (`license = "MIT OR Apache-2.0"`) across every workspace crate.
2. `CONTRIBUTING.md` covering: the ADR process (how a contributor
   proposes a design decision, referencing `.agents/decisions.md`'s
   existing convention), the repository-pattern convention (ADR-014) and
   other structural ADRs a contributor needs to know before their first
   PR, the mandatory-tests convention (ADR-013), and the doc-sync
   requirement (ADR-012).
3. A `CODE_OF_CONDUCT.md` (standard template, e.g. Contributor Covenant —
   not something to author from scratch).
4. PR template and issue templates reflecting the project's actual
   conventions (e.g. a PR touching config fields should be reminded of
   the config-field checklist referenced in MAR-037's provider gateway
   task).

### Design decisions — stated explicitly

- **Dual MIT/Apache-2.0, no CLA.** Consistent with a huge portion of the
  Rust ecosystem's default licensing convention; a Contributor License
  Agreement is explicitly not adopted — flagged so it doesn't get added
  later without a deliberate reason, since CLAs are a meaningfully
  different (and more friction-heavy) posture for contributors.
- **ffmpeg/GPL licensing boundary documented in CONTRIBUTING.md**,
  referencing the MAR-040 decision not to vendor ffmpeg — a contributor
  proposing to bundle a GPL dependency needs to know that's a rejected
  pattern before proposing it.

### Out of scope

- Actually recruiting/onboarding contributors — this task only prepares
  the guardrails
- A formal governance model (single-maintainer project for now — no
  need to invent a committee structure this doesn't have)

### Acceptance criteria

- [ ] License files present and `Cargo.toml` license fields correct
      across every workspace crate
- [ ] `CONTRIBUTING.md` references the actual existing ADR/testing/
      doc-sync conventions by name, not generic boilerplate
- [ ] PR/issue templates committed
- [ ] `.agents/context.md` updated noting the no-CLA decision

### Key constraints from existing ADRs

- ADR-012 (doc sync), ADR-013, ADR-014 — all referenced from
  `CONTRIBUTING.md`, not restated differently

### Dependencies

- None — can be done any time, though logically before actively seeking
  outside contributors

---

## MAR-043: Benchmark suite (scan speed, idle RAM) vs Jellyfin

### Context

`benchmarks.md` already has a working `mariner-bench` harness and real
scan-speed numbers (6,193 files in 48ms) against Mariner's own north
star. What's explicitly still missing, per that doc: idle RAM
measurement (flagged ⏳, deferred to this task) and any actual
side-by-side comparison against Jellyfin — everything recorded so far is
Mariner-only.

### Description

1. **Idle RAM measurement**, closing the gap `benchmarks.md` names
   directly: sample `/proc/self/status` RSS for the running server
   process at idle, separate from the scan-bench binary's own
   measurement (the doc notes these need to run separately).
2. **A real Jellyfin-comparison harness**: same dataset (the existing
   6,193-file Movies/TV Shows library), same hardware, run against a
   comparably-configured Jellyfin instance for scan time and idle RAM.
3. **Fair-comparison methodology stated up front** — the existing bench
   doc already flags that Mariner's 48ms is filesystem-scan-only and
   explicitly "not comparable to Jellyfin/Plex's scan time which
   includes metadata/ffprobe work Mariner hasn't added yet at that
   point." This task must compare like-for-like: either both tools'
   pure filesystem scan (if Jellyfin's can be isolated) or both tools'
   full scan+enrichment path, not Mariner's fast path against Jellyfin's
   slow path.
4. Publish results in the same `benchmarks.md` format/rigor already
   established — recorded runs with real commands and output, not
   summarized claims.

### Design decisions — stated explicitly

- **Comparison must be like-for-like or explicitly caveated when it
  can't be**, following the existing document's own precedent of
  flagging what's and isn't comparable rather than letting a favorable
  number stand unqualified. If Jellyfin's scan can't be cleanly isolated
  from its metadata fetching, the doc says so explicitly rather than
  publishing a misleading headline number.
- **Same hardware, same dataset, documented environment** — reusing the
  existing `mariner-hq` NAS environment and the same 6,193-file dataset
  already benchmarked, so results are directly comparable to Mariner's
  own existing numbers, not a new dataset that can't be cross-referenced.

### Out of scope

- Streaming/transcoding throughput comparison (a different, harder
  benchmark — separate future task if pursued)
- Comparison against Plex/Emby (Jellyfin only, per the task title)
- Continuous/automated regression benchmarking in CI — this is a
  point-in-time comparative measurement

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Idle RAM measured and recorded against the ~20MB north star,
      closing the ⏳ gap in `benchmarks.md`
- [ ] Jellyfin comparison run recorded with the same rigor (real
      commands, real output, environment documented) as existing runs
- [ ] Any non-like-for-like aspect of the comparison explicitly flagged
      in the write-up, not glossed over
- [ ] `benchmarks.md` updated in place, preserving its existing format

### Key constraints from existing ADRs

- ADR-009 (perf-sensitive tasks checked against north-star numbers)

### Dependencies

- MAR-004/005 (scanner), MAR-024 (enrichment, for full-path comparison
  if pursued)
- Existing `mariner-bench` harness and dataset

---

## MAR-044: Trickplay scrubbing thumbnails

### Context

Seek-bar thumbnail previews — generated once per item, served on demand
during seeking. Complements the existing technical-probe (MAR-021) and
subtitle (MAR-030) on-demand-generation-then-cache pattern this project
already uses consistently.

### Description

1. Thumbnail sprite generation via ffmpeg: sample frames at a fixed
   interval (e.g. every 10s of runtime), composited into a sprite sheet
   or stored as individual small images, plus a manifest mapping
   timestamp → sprite position.
2. Generation trigger and caching strategy consistent with the project's
   established pattern (MAR-021's probe, MAR-030's subtitle extraction):
   on-demand at first request, or as part of enrichment (MAR-024) —
   decided explicitly below.
3. Serving endpoint returning the sprite sheet/manifest for a given
   `media_item_id`, consumable by a seek-bar UI.

### Design decisions — stated explicitly

- **Generated during enrichment (MAR-024), not purely on-demand**,
  unlike subtitles/probing. Rationale: unlike a subtitle track a user
  might never touch, trickplay data has near-100% eventual use — anyone
  who seeks at all triggers it — so deferring generation to first-seek
  produces a visible stall in the seek bar the first time, which is
  worse UX than a slightly longer enrichment pass. This is a deliberate
  divergence from the project's usual on-demand-then-cache pattern,
  flagged explicitly so it doesn't read as inconsistency.
- **Fixed sampling interval (e.g. 10s), no adaptive interval based on
  content length** — v1 simplicity; a 3-hour movie and a 20-minute
  episode use the same interval, accepting a larger sprite sheet for
  longer content rather than variable logic.

### Out of scope

- Adaptive/variable sampling intervals
- Re-generation on file changes beyond what MAR-005's freshness check
  already triggers for other probed data

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: sprite generation produces the expected frame count
      for a known-duration test file, manifest correctly maps timestamp
      to sprite position, an item without generated trickplay data
      returns a clean 404 rather than erroring, freshness/re-generation
      respects the same probe-if-missing guard pattern as MAR-021
- [ ] `.agents/context.md` updated with the during-enrichment decision
      and rationale (explicitly noting the divergence from the
      on-demand pattern)

### Key constraints from existing ADRs

- ADR-006, ADR-009 (perf — this adds to enrichment's per-item cost,
  should be measured), ADR-012, ADR-013, ADR-014

### Dependencies

- MAR-024 (enrichment pipeline — generation hooks in here)
- MAR-021 (ffprobe/ffmpeg usage pattern this follows)

---

## MAR-045: Skip intro/credits (chapter/marker-based)

### Context

Chapter/marker-based, not fingerprint-based — a meaningfully smaller
scope than Jellyfin's intro-skip plugin (which can use audio
fingerprinting against a shared database). This task uses only markers
Mariner can derive locally: embedded chapter data or manually-set
markers, not cross-library fingerprint matching.

### Description

1. **Embedded chapter detection** via ffprobe (extending the existing
   MAR-021 probe) — many files, especially TV rips, already carry
   chapter markers that can identify intro/credits boundaries by
   position/naming convention (e.g. a chapter literally named "Intro").
2. **Manual marker override**: since not every file has usable embedded
   chapters, allow an admin/user to manually set intro-start/intro-end/
   credits-start timestamps for an item, stored alongside the probed
   data — following the same override-doesn't-get-silently-clobbered
   principle as MAR-012's metadata overrides.
3. **Player-facing endpoint** returning the skip-relevant timestamps for
   an item, consumed by a "Skip Intro" / "Skip Credits" UI button.

### Design decisions — stated explicitly

- **No audio/video fingerprinting in v1.** This is explicitly a smaller
  bet than Jellyfin's plugin — no shared fingerprint database, no
  cross-library "this is definitely the same intro as episode 2"
  matching. Only embedded chapter markers and manual overrides. Flagged
  explicitly so it reads as a deliberate scope decision, not a missed
  opportunity to match Jellyfin's plugin capability.
- **Manual markers follow the override precedent (ADR-011)**: a manually
  set marker is never silently overwritten by a later re-probe that
  finds embedded chapter data — same non-destructive principle as
  MAR-012.

### Out of scope

- Audio/video fingerprinting-based intro detection
- A shared community fingerprint database
- Automatic detection heuristics beyond named/positioned chapter markers

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: embedded chapter data correctly identifies intro/
      credits boundaries when present and named/positioned
      unambiguously, a manual override is never clobbered by a
      subsequent automated probe, an item with neither embedded nor
      manual markers returns a clean "no skip data" response rather
      than a guess
- [ ] `.agents/context.md` updated with the no-fingerprinting scope
      decision and the override-precedence rule

### Key constraints from existing ADRs

- ADR-006, ADR-011 (override non-destructiveness), ADR-012, ADR-013,
  ADR-014

### Dependencies

- MAR-021 (ffprobe chapter extraction)
- MAR-012 (override pattern being extended here)

---

## MAR-046: Offline downloads / mobile sync

### Context

Flagged earlier as a real differentiator by omission — Plex Pass gates
this, Jellyfin's app support is inconsistent. Since the project's stance
is "no paywalled features ever," shipping this free is a direct,
intentional contrast with Plex specifically.

### Description

1. **Download-eligible rendition selection**: reuses MAR-028/029's
   transcode decision logic to produce a client-appropriate file for
   offline storage — likely a fixed, lower-bitrate rendition rather than
   the original file, to keep mobile storage reasonable (a decision
   point, see below).
2. **Download manifest/tracking**: server-side record of what's been
   downloaded to which device/user, to support the device-management
   screen (MAR-073 in the backlog) showing "3 downloads on this device."
3. **Sync-back of playback position** once a device reconnects — a
   downloaded-and-watched-offline item's resume position (MAR-025)
   should reconcile with the server on next connection, not silently
   lose progress.
4. **Expiry/cleanup policy** for stale downloads (a device that
   downloaded something and never reconnected shouldn't hold a
   server-side allocation forever — mirrors MAR-031's segment-TTL
   precedent).

### Design decisions — stated explicitly

- **Downloads use a fixed lower-bitrate rendition, not the original
  file**, by default — consistent with the "fixed rendition ladder, not
  dynamic" philosophy already established in MAR-031/032. A future
  quality picker is possible but not v1.
- **Position sync is last-write-wins on reconnect**, consistent with the
  same reasoning already applied to MAR-025 (no cross-device merge
  logic) — the most recent position update wins, whether it came from
  online or offline playback.
- **No DRM/encryption on downloaded files in v1.** Flagged explicitly:
  this is a self-hosted personal-library tool, not a licensed-content
  platform: a downloaded file is a normal file on the device.

### Out of scope

- DRM-protected downloads
- User-selectable download quality (fixed rendition only, v1)
- Background/scheduled auto-downloads (explicit user-initiated only)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a download request produces the fixed-rendition file
      correctly, download tracking records device/user/item, playback
      position from offline use reconciles correctly on reconnect
      (last-write-wins verified), stale/expired download records are
      cleaned up per the TTL policy
- [ ] `.agents/context.md` updated with the fixed-rendition and
      last-write-wins decisions

### Key constraints from existing ADRs

- ADR-006, ADR-011 (cleanup policy stated explicitly, same spirit as
  MAR-031/032), ADR-013, ADR-014

### Dependencies

- MAR-025 (playback state, for sync-back)
- MAR-028/029 (transcode rendition production)
- MAR-034 (multi-user, for per-device/per-user download tracking)

---

## MAR-047: Cross-server watch-state sync

### Context

Smaller-scope, Trakt-style: syncing watch state (not full libraries)
across two separate Mariner instances — e.g. a home server and a
travel/secondary server — rather than any kind of clustering or shared
storage.

### Description

1. **Pairing mechanism** between two Mariner instances — likely reusing
   the token-based approach already established for guest sharing
   (MAR-037/036), scoped instead to server-to-server sync rather than
   guest access.
2. **Sync payload**: playback state (MAR-025) and favorites (MAR-022)
   for matching items — matching is the hard part, see design decision
   below.
3. **Periodic or triggered sync**, not necessarily real-time — a
   background job or an on-connect reconciliation, not a persistent
   live link between servers.

### Design decisions — stated explicitly

- **Item matching across servers uses external provider IDs (TMDb/TVDb/
  MusicBrainz IDs already stored via MAR-024's enrichment), not
  filenames or local database IDs.** Local IDs are meaningless across
  two independent databases; provider IDs are the only stable
  cross-server identity a matched, enriched item has. An unmatched
  (never-enriched) item on either side simply can't sync — stated
  explicitly rather than attempting fuzzy filename matching, which
  would be unreliable.
- **Sync is watch-state only, not library/file sync.** This task does
  not move media files or metadata between servers — only playback
  position and favorite status for items that independently exist
  (and are independently enriched) on both.
- **Last-write-wins on conflicting state**, consistent with MAR-025/048's
  established precedent — no merge logic for a position update that
  happened on both servers before a sync ran.

### Out of scope

- Any form of media file transfer between servers
- Real-time/live sync (this is periodic/triggered reconciliation)
- Syncing anything beyond playback state and favorites (no collections,
  no smart playlists, no user accounts)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: two servers with the same item (matched via shared
      provider ID) correctly sync playback state, items unmatched
      between servers (different provider ID or unenriched) are
      correctly skipped rather than mismatched, conflicting state
      resolves last-write-wins, pairing token follows the same
      revocation/expiry model as MAR-037's guest tokens
- [ ] `.agents/context.md` updated with the provider-ID matching decision
      and its "unenriched items can't sync" consequence

### Key constraints from existing ADRs

- ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-024 (enrichment — provider IDs are the matching key)
- MAR-025 (playback state), MAR-022 (favorites)
- MAR-037 (token model being reused for pairing)

---

## MAR-048: Webhooks / activity feed

### Context

Per the API roadmap's cross-cutting infrastructure notes, `EventBus`
already exists in the codebase with only `LoggingSubscriber` registered
— this task is explicitly named there as "a single SSE bridge over the
existing `EventBus`" serving multiple backlog features (party mode
MAR-049, presence MAR-058, activity feed itself). This task builds that
bridge and the webhook delivery on top of it, rather than inventing new
event infrastructure.

### Description

1. **New `EventBus` subscribers**: a webhook-dispatch subscriber
   (delivers configured events to admin-configured URLs) and an
   activity-feed subscriber (persists recent events for in-app display),
   alongside the existing `LoggingSubscriber` — not replacing it.
2. **SSE endpoint** (`GET /events`, per the roadmap doc's naming) as the
   shared real-time bridge multiple future features build on — this
   task builds the bridge itself; consuming features (party mode,
   presence) are separate tasks that plug into it.
3. **Webhook configuration**: admin-defined webhook URLs + event-type
   subscriptions (new item added, enrichment complete, etc.), with
   delivery retry/failure handling.
4. **Activity feed persistence and query endpoint**: a bounded,
   queryable log of recent events for display (not unbounded — a
   retention/pruning policy, see below).

### Design decisions — stated explicitly

- **Additive subscriber, `LoggingSubscriber` stays.** New subscribers
  attach to the existing `EventBus` without touching what's already
  wired — this task is purely additive to working infrastructure.
- **Webhook delivery is fire-and-forget with bounded retry**, not a
  guaranteed-delivery queue — an admin's webhook endpoint being down
  doesn't block or degrade the server; failed deliveries are logged and
  retried a bounded number of times, then dropped. Stated explicitly so
  it's clear this isn't a durable message queue.
- **Activity feed has a retention window/cap**, not unbounded growth —
  consistent with the project's general instinct (segment TTL in
  MAR-031, download expiry in MAR-046) toward explicit cleanup policies
  rather than silently accumulating data forever.

### Out of scope

- Guaranteed-delivery/durable webhook queueing
- Party mode, presence, or any other specific SSE-consuming feature —
  this task only builds the shared bridge those depend on
- Configurable per-event webhook payload templating (fixed payload
  shape per event type, v1)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: SSE endpoint delivers a published event to a
      connected client, webhook subscriber delivers to a configured URL
      and retries on failure up to the bounded limit then stops,
      activity feed persists and correctly prunes beyond its retention
      window, `LoggingSubscriber` continues functioning unaffected by
      the new subscribers
- [ ] `.agents/context.md` updated noting this is the shared SSE bridge
      MAR-049/075/086 build on, plus the retry-bound and retention-window
      values

### Key constraints from existing ADRs

- ADR-002 (Axum/tokio — SSE), ADR-006, ADR-011 (retention policy stated
  explicitly), ADR-013, ADR-014

### Dependencies

- Existing `EventBus` infrastructure (`LoggingSubscriber` already
  registered)
- MAR-034 (admin role, to gate webhook configuration)
---
 
## Phase 1 — Pure backend (no UI surface)

- MAR-049: Server-authoritative party mode (shared playback sessions, with watch-together ready-check start gate)
- MAR-050: Transcode-reason transparency (why this file is transcoding)
- MAR-051: Live TV / DVR (tuner + EPG) — flagged v2, not v1
- MAR-052: QR-code device pairing
- MAR-053: Per-profile automatic subtitle language memory
- MAR-054: Smart unconfigured home screen ordering
- MAR-055: "On this day" home-video resurfacing
- MAR-056: Expiring-content calendar view
- MAR-057: One-tap "send to TV" handoff
- MAR-058: Household activity presence (opt-in "who's watching where")
- MAR-059: Auto-generated pre-resume recap (metadata-sourced, non-AI, spoiler-safe)
- MAR-060: Smart duplicate-file detection with merge prompts
- MAR-061: Import wizard from Plex/Jellyfin/Emby
- MAR-062: Idle/energy shutdown scheduling for home server hardware
- MAR-063: "Add via URL/barcode" media request
- MAR-064: Accessibility audio-description track support
- MAR-065: Local network auto-discovery for mobile app
- MAR-066: Simple parental screen-time limits (separate from content rating)
- MAR-067: Per-library scan schedule (nightly/weekly, not just manual/on-demand)
- MAR-068: Bulk metadata edit (apply a genre/rating/collection fix across many selected items at once)
- MAR-069: Watch-time stats per user (simple "you watched X hours this month" summary)
- MAR-070: Chapter marker browsing/jump-to-chapter UI (backend marker support)
- MAR-071: Configurable default subtitle/audio track rules
- MAR-072: Storage location move/migrate helper
- MAR-073: Simple bandwidth cap setting for remote streams
## Phase 2 — Scaffolding UIs (baseline UI shell/framework needed before anything else can build on it)
 
- MAR-074: Web UI
- MAR-075: Chromecast casting support
## Phase 3 — Mixed backend + frontend (meaningful work on both sides in the same task)
 
- MAR-076: Metadata match confidence UI (surfacing needs_review)
- MAR-077: One-click setup wizard with auto-detected folders
- MAR-078: Plain-language error messages
- MAR-079: "Request something" inbox for non-admin users
- MAR-080: Automatic "what's new" weekly digest
- MAR-081: Kid-safe simplified home screen mode
- MAR-082: Zero-setup guest share landing page
- MAR-083: Gesture-based mobile remote control
- MAR-084: Plain-English storage/health dashboard
- MAR-085: Auto-generated movie night shuffle ("surprise me" queue)
- MAR-086: Photo-based cast recognition browsing
- MAR-087: One-tap "fix this" metadata re-match button
- MAR-088: Multi-language UI with auto device-locale detection
- MAR-089: Grandparent mode (large-text, high-contrast, minimal UI)
- MAR-090: Plain-language backup/restore wizard
- MAR-091: Family profile avatars with PIN-free quick-switch
- MAR-092: Guided first-scan progress with plain-language stages
- MAR-093: One-button "share my server" invite flow
- MAR-094: Read-only public library page
- MAR-095: Media file health check (flags surfaced in UI)
- MAR-096: Client device management screen
- MAR-097: First-run guided tour / onboarding checklist
## Phase 4 — Fully frontend (polish on top of already-existing backend capability)
 
- MAR-098: Plain-language roadmap/changelog screen
- MAR-099: Custom home screen row builder
 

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
- MAR-025: Playback resume state
- MAR-026: Smart playlists (rules + read-time evaluation + full CRUD and evaluation endpoints)
- MAR-027: Direct play streaming
- MAR-028: Software transcoding (ffmpeg)
- MAR-029: Hardware transcoding (NVENC)
- MAR-030: Subtitle tracks (discovery, on-demand extraction, WebVTT conversion, serving)
- MAR-031: HLS adaptive-bitrate streaming (fixed 1080p/720p/480p ladder, TTL-based segment cleanup)
- MAR-032: Auth (session-based, first-run admin registration, Argon2id password hashing)
- MAR-033: Multi-user (two-role model, admin-invite, per-user library access, default-deny)
- MAR-034: Parental controls (per-user max content rating, query-layer enforcement on browse/search/smart-playlists, PIN-gated session override)
- MAR-035: Remote access (TLS, forwarded headers, trusted proxies, reverse proxy docs)
- MAR-036: Guest sharing (admin-issued time-limited share tokens scoped to one library or one item; guest browse/stream via token-scoped endpoints; revocation independent of expiry)
- MAR-037: Metadata provider gateway
