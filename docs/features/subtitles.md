# Subtitles

Mariner discovers, converts, serves, and (optionally) downloads subtitles.

## Discovery

`GET /api/v1/items/{id}/subtitles` returns the tracks known for an item:

- **Embedded streams** — written by the probe write path (ffprobe) with
  `language`, `title`, `forced`, `default`, and `hearing_impaired`
  dispositions. A probed item is served from the DB with no ffprobe call; an
  unprobed item requests a probe and returns sidecars for that request.
- **Sidecar files** — co-located files matching the media stem with an optional
  language / forced suffix (`Movie.en.srt`, `Movie.en.forced.srt`). Language
  detection is best-effort (common ISO 639-1/2 codes); an unrecognized suffix
  stores an unknown language, never a guess.

A discovery failure for embedded streams degrades to sidecar-only (warned, not
fatal). Items whose file the scanner marked missing are rejected.

## Formats

| Format | Source | Served as |
|---|---|---|
| `srt` (SubRip, `mov_text`) | embedded / sidecar / downloaded | WebVTT (one-pass ffmpeg extraction, cached) |
| `ass`/`ssa` (SubStation Alpha) | embedded / sidecar | WebVTT (styling is lossy — documented limitation) |
| `vtt` (WebVTT) | embedded / sidecar | served as-is |
| bitmap (`hdmv_pgs_subtitle`, `dvd_subtitle`, …) | embedded | **listed but not servable** — no OCR/burn-in yet; the player shows them disabled |

Every subtitle response includes `servable: bool` so clients do not have to
re-derive it from the format string.

## Pre-extraction

After discovery, embedded text tracks lacking a converted WebVTT cache file are
materialized in the background (`[subtitles] pre_extract`, default on, bounded
by the subtitle job semaphore). Embedded tracks are converted in a **single
ffmpeg pass** (`extract_to_vtt`) instead of extract-then-convert, and the first
`GET …/subtitles/{track_id}` is normally a cache read. Bitmap tracks are
skipped.

## Provider download (optional)

Provider search/download is off by default and configured per provider under
`[subtitles.download]`. Users can search and download missing subtitles from
any enabled provider:

- `GET /api/v1/items/{id}/subtitles/search` — candidate list (language,
  release, SDH/forced).
- `POST /api/v1/items/{id}/subtitles/download` — fetch a candidate, store it
  as a `downloaded` track, then serve it like any other.

**Search anchors episodes on their show.** A movie searches by its own
IMDb/TMDb id (title/year fallback). An episode searches by its **show** —
show title/year, the show's IMDb/TMDb ids, and season/episode — never the bare
episode title; a provider that needs the show id sends it as the parent id
(e.g. OpenSubtitles `parent_imdb_id`/`parent_tmdb_id`).

Providers:

| Provider | Auth | Notes |
|---|---|---|
| OpenSubtitles | API key | Search + download validated against the live service (happy path). |
| SubDL | API key | Shape from the official SubDL API docs; free tier 2,000 req/day. |
| Podnapisi | keyless | Shape from a reference client; ⚠️ unverified against the live service (and its TLS setup is non-standard) — confirm before enabling. |

Security and safety:

- The returned download link is fetched with a redirect-disabled, no-proxy
  client after an SSRF guard (https/http only, no userinfo, no private /
  loopback / link-local / CGNAT hosts, including IPv4-mapped and IPv6 forms).
- Payloads are size-capped (10 MiB) and the format is sniffed server-side.
  Provider ZIP archives (SubDL/Podnapisi) are unpacked to their first file.
- Downloads are deduplicated per `(item, provider, provider_file_id)`, and a
  single item is capped at 25 provider-downloaded tracks (cache/quota guard).
- API keys are env/TOML configuration and are never logged (provider transport
  errors have their URLs stripped before logging).
- The SSRF guard inspects the URL's literal host; DNS is **not** resolved, so a
  provider hostname that resolves to a private address is trusted provider
  configuration (or an admin-set `base_url`). The download client is
  redirect-disabled and no-proxy, which closes the redirect-based bypass.
- Provider API keys are stored in the settings database in plain text — restrict
  filesystem and backup access to the `data/` directory (secrets-at-rest
  trade-off; noted for a future encryption-at-rest pass).

> **Verification status:** OpenSubtitles search/download/preview were manually
> validated against the live service. SubDL follows its published docs; Podnapisi
> is unverified and must be confirmed with the live service before release.

## Configuration

See `[subtitles]` / `[subtitles.download]` in `mariner.toml.example`. These are
also editable in the admin Settings UI: the **Enrichment** card carries a
per-provider toggle (TMDb/TVDb) whose API-key field appears only when the
provider is on, and the **Subtitles** card carries pre-extraction plus a
per-provider block — OpenSubtitles and SubDL each with a toggle and a
reveal-on-enable key field, Podnapisi with a keyless toggle, and the shared
preferred-languages list. API keys are **secret** settings: the value is
stored server-side and never echoed back — the input is masked with show/hide
and copy affordances, and the API reports only whether a key is set.
Secret/provider changes apply after a restart.
Profile language/forced preferences (MAR-155) select the initial track
client-side; server-side selection is a future MAR-111 (burn-in) concern.
