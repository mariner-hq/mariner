# Metadata Provider Research -- the provider universe

**Last updated:** 2026-08-01

This document is the canonical record of external metadata-provider research for
Mariner. It exists so the findings from the 2026-08-01 survey are never lost and
so any future provider task starts from verified facts instead of folklore.

## Methodology & provenance

- Every claim below was verified against **official provider documentation**
  on 2026-08-01 via four parallel research passes (music, anime, movie/TV
  companions, books/comics/subtitles).
- Where a page was unreachable (Cloudflare challenge, login wall, geo-block,
  dead link), the entry is flagged **⚠️ NOT VERIFIED -- needs human confirmation**
  per the project's anti-fabrication rule. Treat nothing under that flag as fact.
- Doc URLs are included per entry so claims can be re-checked.
- The OMDb "1000 requests/day" figure is explicitly **disproven as folklore** --
  it does not appear on the official site.

---

## Decisions (2026-08-01) -- agreed policy for adding providers

The following decisions were agreed with the maintainer and govern every
future provider task. A task is crafted from them: **MAR-038**.

1. **Provider gateway, not one-off wiring.** Metadata fetching moves from the
   hardcoded precedence in `EnrichmentService::search_and_fetch` to a
   configurable, per-library-type ordered list. Providers split into three
   kinds and are never treated as one flat queue:
   - **Match providers** (`search` → id → `fetch_details`): first successful
     match wins; fall through to the next provider on `NotFound`/empty only
     (never on `ProviderFailure`/`RateLimited` -- preserves the tested MAR-024
     semantics).
   - **Field-enrichers** (given a matched item, add fields like overview,
     ratings, tags): always run, merge fields.
   - **Artwork fetchers** (images for a known item): a separate future path --
     does not fit the current `MetadataProvider` trait.
2. **Keyless-first.** Providers that need no API key are added by default and
   give the "it just works" experience legally: iTunes Search API (music),
   Wikipedia/Wikidata (overview fallback), AniList/Kitsu (if anime ever
   lands), Open Library (if books land).
3. **No bundled keys -- explicitly rejected.** Registering Mariner keys and
   distributing them in the binary like Jellyfin is off the table. Reasons:
   keys are per-developer by contract (Trakt/Discogs/Last.fm/Spotify/
   Fanart.tv/OMDb), one shared key means a shared rate-limit pool, a key in
   a public binary is a single point of failure (one abuser gets the project
   key banned for everyone), and it makes the project the abuse liability.
4. **TMDb bundled-fallback: out of scope until legal review.** The
   Jellyfin-style shared TMDb key was discussed as the one tolerated
   exception; it is NOT part of MAR-038. "No open doors for legal abuse."
5. **Per-provider user-key override.** Keyed providers always accept a
   user-supplied key via the existing config layering (env var → file →
   default). No shared keys anywhere.

---

## Current Mariner providers (already implemented)

| Provider | Library types | Key | Notes |
|---|---|---|---|
| TMDb | Movie, TV | provider key in `[providers]` | Movie primary; TV fallback. ~40 req/s soft ceiling per [TMDb docs](https://developer.themoviedb.org/docs/rate-limiting) |
| TVDb | TV | provider key in `[providers]` | TV primary; extended records for genres/cast/seasons |
| MusicBrainz | Music | none | Open API, **1 req/s per IP** (hard), meaningful User-Agent required -- [rate limiting docs](https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting) |
| iTunes | Music | none | Free, no key, no registration. ~20 calls/min. Album/artist/track + artwork URLs. [Apple docs](https://developer.apple.com/library/archive/documentation/AudioVideo/Conceptual/iTuneSearchAPI/) |
| Wikipedia | Movie, TV, Music | none | Field enricher. Multilingual overview fallback. 1 req/s etiquette. [MediaWiki docs](https://www.mediawiki.org/wiki/API:Etiquette) |
| ffprobe | all | -- | Technical probing (MAR-021), not a metadata provider |
| NFO files | all | -- | Local provider, zero network (MAR-010) |

---

## Movie / TV providers

### ✅ Already in Mariner

- **TMDb** -- free key (instant token). Soft ceiling "somewhere in the 40
  requests per second range"; changes at any time; respect 429.
  Source: <https://developer.themoviedb.org/docs/rate-limiting>; OpenAPI spec:
  <https://developer.themoviedb.org/openapi/tmdb-api.json>
- **TVDb** -- free with attribution for <$50k/year revenue; paid tiers above.
  Key from dashboard ("create an account and visit the API keys page").
  No published numeric rate limit. Also has a $12/year per-user subscription
  model per the v4 repo README. Sources:
  <https://thetvdb.com/api-information>, <https://github.com/thetvdb/v4-api>;
  Swagger spec:
  <https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml>
- **Catalog gaps:** TMDb's title search misses some romanized / non-Latin-script
  titles (a catalog/transliteration gap, not a parser bug). The TVDb movie
  fallback covers part of it; the admin health page's manual-resolve modal
  handles the rest (search the English title).

### 🟢 Strong candidates to add

- **Trakt** -- free developer tier; `client_id` sent as `trakt-api-key` header on
  all requests; OAuth2 only for user data (all writes). Verified limits:
  `UNAUTHED_API_GET_LIMIT` 1000 calls / 5 min (app level),
  `AUTHED_API_GET_LIMIT` 1000 calls / 5 min (user level),
  `AUTHED_API_POST_LIMIT` 1 call / s. 429 with `X-Ratelimit` + `Retry-After`.
  **Images must be cached locally -- hotlinking from the Trakt CDN is blocked.**
  Access tokens valid only 7 days. Docs: <https://docs.trakt.tv>
- **Wikipedia / Wikidata (Wikimedia)** -- completely free, **no key**, but a
  descriptive User-Agent is mandatory. MediaWiki Action API has no hard read
  limit (be considerate, use `maxlag`); the Wikidata SPARQL endpoint (WDQS) has
  hard quotas: 60 s query deadline, 60 s processing per client per 60 s window,
  30 error queries/min, max 5 parallel queries/IP, 429 + possible ban on
  repeat abuse. Notably useful as a multilingual fallback when TMDb's
  Latin-script search misses titles (e.g. non-Latin-script libraries).
  <https://www.mediawiki.org/wiki/API:Etiquette>,
  <https://www.wikidata.org/wiki/Wikidata:SPARQL_query_service>

### 🟡 Possible with caveats

- **OMDb** -- free API key (issued via email form). ⚠️ **No rate limit is
  documented anywhere on the official site** -- the widely-cited ~1000
  requests/day is unconfirmed folklore. Poster API is Patreon-only. Data is
  user-contributed, licensed CC BY-NC 4.0. Low value given TMDb already covers
  movies. Docs: <https://www.omdbapi.com>

### ❌ Not viable

- **JustWatch** -- **no official public API exists** (verified: developer page
  returns 404; the JSON endpoints the web app uses are undocumented and
  unofficial -- do not rely on them).
- **IMDb** -- no official public API (well-known; not re-verified this session).
- **Metacritic / Letterboxd / OpenCritic** -- no public APIs (well-known; not
  re-verified this session).
- **Douban** -- ⚠️ NOT VERIFIED (unreachable from the research environment;
  likely geo-blocked to mainland China). Known to require app approval.
  Not worth pursuing for a global product.

---

## Music providers

### ✅ Already in Mariner

- **MusicBrainz** -- open access, no key. 1 req/s per IP (hard, 503 on exceed),
  meaningful User-Agent required. Source:
  <https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting>

### 🟢 Strongest candidate to add

- **iTunes Search API** -- **free, no key, no registration.** REST (JSON/JSONP).
  No rate limit documented. Catalog-only (iTunes/App/iBooks/Mac App Store
  search + ID lookup) -- album/artist/track + artwork URLs. Promo content
  (previews, artwork) may only be used to promote store content. Docs:
  <https://developer.apple.com/library/archive/documentation/AudioVideo/Conceptual/iTuneSearchAPI/index.html>

### 🟡 Possible with caveats

- **Discogs** -- free; unauthenticated 25 req/min (no search, no image URLs);
  authenticated 60 req/min (registration → user token or consumer key/secret;
  search + image URLs require auth). OAuth 1.0a, not OAuth 2. Unique
  User-Agent mandatory. Data dumps CC0, but some API data restricted by their
  ToS. Docs: <https://www.discogs.com/developers>
- **Last.fm** -- free API account. ⚠️ No numeric rate limit published (TOS:
  limits "in our sole discretion"). Non-commercial use only without a
  commercial agreement; must credit Last.fm. Scrobble/now-playing need a user
  session. Docs: <https://www.last.fm/api>, <https://www.last.fm/api/tos>
- **Deezer** -- free; ⚠️ no numeric rate limit published (main API page is
  login-gated). Grants only 30s audio extracts; full-length track URLs must
  never be exposed to end users. Docs:
  <https://developers.deezer.com/api>, <https://developers.deezer.com/guidelines>
- **Spotify Web API** -- free developer tier, but docs state "You need a
  Spotify Premium account to use the Web API". Every request requires OAuth 2.0
  (client credentials / auth code / PKCE). Rolling 30-second rate window, no
  single published number; 429 with `Retry-After`; extended quota via
  application. Metadata only -- no lyrics. Docs:
  <https://developer.spotify.com/documentation/web-api>
- **Genius** -- free client registration (client_id/secret, Bearer token).
  ⚠️ No rate limit published. Non-commercial only without license. **Lyrics are
  not returned as raw text** -- annotations/referents with
  `text_format` (plain/html/dom). Docs: <https://docs.genius.com>

### 🔴 Wrong fit for Mariner

- **AcoustID** -- free non-commercial; max 3 req/s; but **requires Chromaprint
  audio fingerprints**, not filenames -- orthogonal to Mariner's filename-based
  enrichment. Returns MusicBrainz-linked metadata. Docs:
  <https://acoustid.org/webservice>

---

## Anime providers (relevant only if Mariner adds an anime library type)

| Provider | Free | Key | Verified limits | Notes |
|---|---|---|---|---|
| **AniList** | ✅ | ❌ none for public reads | **90 req/min** (429 + 1-min timeout; 30/min is only a *temporary degraded state* the docs currently warn about) | GraphQL. OAuth only for private/mutating. Tokens last 1 year, no refresh. Docs: <https://docs.anilist.co> |
| **Kitsu** | ✅ | ❌ none for public GETs | ⚠️ none documented | JSON:API. App registration "not yet implemented". NSFW hidden unauthenticated; search via Algolia; 20/page cap. Docs: <https://github.com/hummingbird-me/api-docs> |
| **Jikan** (unofficial MAL) | ✅ | ❌ none | **3 req/s, 60/min, unlimited daily** | Open-source scraper, not affiliated with MAL. Read-only; 24h cache; user-list endpoints discontinued 2022-05-01; upstream MAL ban risk. Docs: <https://docs.api.jikan.moe> |
| **MyAnimeList v2** | ✅ open beta | ✅ free | ⚠️ NOT VERIFIED (docs login-gated) | Characters/people endpoints undocumented -- "Don't use them". Docs: <https://myanimelist.net/apiconfig> |
| **AniDB** | ⚠️ NOT VERIFIED | ⚠️ | ⚠️ NOT VERIFIED | Cloudflare-blocked, no archived docs; reputation for strict limits/ban-on-abuse could not be confirmed |

---

## Books / comics / games / subtitles (future library types)

- **Open Library** -- free, **no key**. Documented limits: 1 req/s default,
  3 req/s with a User-Agent + contact email header; aggressive rate limiting
  or blocking for scraping/bulk harvest. Explicitly "not intended to serve as
  a data backend for third-party services". Docs:
  <https://openlibrary.org/developers/api>
- **Google Books** -- free; API key **required** for public data (key or OAuth
  token). ⚠️ Exact quota NOT VERIFIED (shown in the API Console, login
  required). Results geo-restricted by requester IP; `maxResults` cap 40.
  Docs: <https://developers.google.com/books/docs/v1/getting_started>
- **Comic Vine** -- free, **non-commercial only** (commercial use revokes the
  key); key via login/signup. Documented limit: **200 requests per resource
  per hour** + velocity detection. XML and JSON. Must link back/credit; no
  redistribution. Docs: <https://comicvine.gamespot.com/api/>
- **IGDB (games)** -- free for non-commercial (and commercial via partnership);
  requires a Twitch account (2FA) + app registration, then OAuth2
  client_credentials for a Bearer token. **4 req/s, max 8 in-flight**; tokens
  expire in 60 days; max 25 active tokens per app. Apicalypse query language;
  no browser/CORS (server-side only). Docs: <https://api-docs.igdb.com>
- **OpenSubtitles** -- `https://api.opensubtitles.com/api/v1`. Search/download
  (happy path) manually validated against the live service; request/response
  shape cross-checked against a reference client. Episode searches use
  `parent_imdb_id`/`parent_tmdb_id` + `season_number`/`episode_number`.
  Documented docs are JS-rendered; exact error codes/quota tuning still need
  confirmation. Also: **SubDL** (`https://api.subdl.com/api/v1`, official API
  docs, free 2,000 req/day) and **Podnapisi** (`https://www.podnapisi.net`,
  keyless, shape from a reference client, unverified). Relevant to
  MAR-030/MAR-111 (subtitle extraction + ecosystem).

---

## Artwork providers (the missing category)

- **Fanart.tv** -- ⚠️ **NOT VERIFIED this session** (Cloudflare challenge;
  legacy Apiary mirror is JS-rendered). This is the artwork provider Jellyfin
  uses for posters/backdrops/logos (via Trakt's data). Community knowledge
  (unconfirmed here): free API key with an application/approval step.
  **Architectural note:** it does not fit the `MetadataProvider` trait
  (`search` + `fetch_details`) -- it is an image fetcher for known items and
  belongs to a future *local artwork download* task (Mariner currently stores
  `poster_url` strings only). Needs human verification before any decision.

---

## Recommendation matrix (for Mariner's current scope)

Policy applied: **keyless providers ship by default; keyed providers accept
user keys only; no bundled keys** (see Decisions, 2026-08-01).

| Tier | Provider | Why |
|---|---|---|
| **Shipped (MAR-037)** | **iTunes Search API** | Free, no key, no registration; fits Music today; complements MusicBrainz with artwork + store catalog |
| **Shipped (MAR-037)** | **Wikipedia / Wikidata** | Free, no key; multilingual overview fallback when TMDb misses (e.g. non-Latin-script titles) |
| **Deferred -- user key only** | Trakt | Free `client_id`; companion ratings/watch data; images must be cached locally; pairs with future MAR-025/033 user work |
| **Deferred -- user key only** | Discogs / Last.fm / Spotify | Music supplements; each has auth friction or unpublished limits -- only if MusicBrainz + iTunes prove insufficient |
| **Deferred -- user key only** | OMDb | Low value over TMDb; poster API is Patreon-only |
| **Future library types** | AniList / Kitsu (anime), Open Library / Google Books (books), Comic Vine (comics), IGDB (games) | Only if those library types are ever added; anime/book/games providers are keyless or user-key |
| **Bundled keys** | -- | **Never.** See Decisions §3–§4 |

### MAR-037 scope (shipped)

- Implemented the **gateway** (match / field-enricher / artwork separation,
  per-library-type order, fall-through on NotFound only).
- Shipped **iTunes Search API** and **Wikipedia/Wikidata** as the first keyless
  providers.
- **User keys only** for keyed providers; TMDb bundled-fallback is explicitly
  out of scope pending legal review.

---

## NOT VERIFIED list (needs human confirmation before any integration)

The following could not be verified from official sources on 2026-08-01:

- **Fanart.tv** -- Cloudflare-gated; key process and rate limits unconfirmed.
- **OpenSubtitles** -- search/download manually validated (happy path); the
  official docs are JS-rendered; error codes/quota tuning unconfirmed.
- **Podnapisi** -- API shape taken from a reference client; unverified against
  the live service, and its TLS configuration is non-standard.
- **AniDB** -- Cloudflare-blocked, no archived docs.
- **MyAnimeList v2** -- docs login-gated; rate limits unknown.
- **Douban** -- unreachable from research environment (geo-blocked).
- **OMDb quota** -- no rate limit documented on the official site at all; the
  ~1000/day figure is folklore.
- **Deezer, Genius, Last.fm, Google Books, Kitsu** -- numeric rate limits not
  published in reachable official docs.
