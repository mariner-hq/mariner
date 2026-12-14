---
id: 108
title: "Fresh-install metadata: per-install keys, opt-in TVmaze, honest no-key state"
status: accepted
area: backend
date: 2026-12-14
enforced_by:
  - crates/core/src/config/tests.rs
  - crates/db/src/models/browse_query/tests.rs
  - crates/providers/src/providers/tvmaze.rs
---

# ADR-108: Fresh-install metadata: per-install keys, opt-in TVmaze, honest no-key state

## Rule

1. Every install supplies its own provider credentials. No bundled or shared
   key ships with the artifact, and no scraping is used.
2. Built-in defaults stay Movies `tmdb -> tvdb`, TV `tvdb -> tmdb`, Music
   `musicbrainz -> itunes` plus `wikipedia`. TVmaze is keyless, TV-only,
   opt-in (`providers.tvmaze.enabled`, default false), and always last in the
   TV chain; it never enters the movie chain. Configured TMDb or TVDb wins.
3. A keyed provider with no key is omitted at boot; `ProviderEntry.enabled:
   false` removes any provider, keyless included.
4. A non-empty title makes a movie or show presentable (ADR-083 amendment):
   movie metadata title or title override; show non-empty `tv_shows.title` or
   a presentable episode. Browse, search, and detail show these items; the
   home art gate stays; home distinguishes "no items" from "items exist but
   nothing is presentable".
5. Provider keys, provider enabled toggles, and the TVmaze toggle are hot
   settings (ADR-107): validation precedes persistence and the gateway swap;
   an invalid key is never stored or swapped in; keys stay redacted. A
   `RateLimited` provider cools down for about 60 seconds and falls through.
6. TVDb v4 keys are project-scoped; subscriber PIN support is out of scope and
   called out in the UI copy.

## Enforcement

- `crates/core/src/config/tests.rs` - default chains, TVmaze opt-in TV-only
  last placement, disabled entries, active-key selection.
- `crates/db/src/models/browse_query/tests.rs` - keyless show presentability;
  empty titles hidden; a presentable episode keeps a show visible.
- `crates/providers/src/providers/tvmaze.rs` - TV-only search, endpoints,
  20 req/10 s rate limit, 429 cooldown behavior.

## Legal verdict

Bundled or shared keys are rejected. TMDb's API Terms of Use license the APIs
on a "non-exclusive, non-transferable, non-sublicensable" basis and forbid
selling, leasing, or sublicensing the APIs, access to them, or TMDb Content
(https://www.themoviedb.org/api-terms-of-use). TVDb's ToS grants a
"non-transferable ... limited license to access and use the API solely for the
product or project for which you have been provided access" and forbids
licensing, sublicensing, distributing, or transferring the API or the Data,
and forbids sharing an account or PIN (https://thetvdb.com/tos). OMDb is
rejected: personal, non-commercial use only, with no indexing (4.2.4) and no
derivative works (4.2.6) (https://www.omdbapi.com/legal.htm). IMDb is
rejected: no general API; datasets are personal, non-commercial only, must not
be altered, republished, resold, or repurposed into a movie-information
database, and scraping is prohibited
(https://help.imdb.com/article/imdb/general-information/can-i-use-imdb-data-in-my-software/G5JTRESSHJBBHTGX).
TVmaze is used under CC BY-SA 4.0 with attribution and ShareAlike noted
(https://www.tvmaze.com/api); its API allows at least 20 calls per 10 seconds
per IP.

## Consequences

- A fresh install with no keys is usable with filename titles and an honest
  home prompt instead of broken cards; enrichment adds provider metadata and
  artwork.
- TVDb remains an advanced project-key path until a subscriber PIN field
  exists.
- TVmaze's attribution lives on the About page; the CC BY-SA notice appears on
  the opt-in toggle and in the provider hint.
