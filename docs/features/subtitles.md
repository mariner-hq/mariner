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

When `[subtitles.download] enabled = true` and an API key is set, users can
search and download missing subtitles from OpenSubtitles:

- `GET /api/v1/items/{id}/subtitles/search` — candidate list (language,
  release, SDH/forced).
- `POST /api/v1/items/{id}/subtitles/download` — fetch a candidate, store it
  as a `downloaded` track, then serve it like any other.

Security and safety:

- The returned download link is fetched with a redirect-disabled, no-proxy
  client after an SSRF guard (https/http only, no userinfo, no private /
  loopback / link-local / CGNAT hosts, including IPv4-mapped and IPv6 forms).
- Payloads are size-capped (10 MiB) and the format is sniffed server-side.
- Downloads are deduplicated per `(item, provider, provider_file_id)`.
- The API key is env/TOML configuration and is never logged.

> **Verification status:** the OpenSubtitles request/response shape is
> implemented from the public v1 REST convention but has **not** been verified
> against live official docs (see `docs/metadata-provider.md`). It must be
> confirmed with a real key before release.

## Configuration

See `[subtitles]` / `[subtitles.download]` in `mariner.toml.example`. These are
also editable in the admin Settings UI: the **Enrichment** card carries a
per-provider toggle (TMDb/TVDb) whose API-key field appears only when the
provider is on, and the **Subtitles** card carries pre-extraction plus an
OpenSubtitles toggle whose key field is revealed the same way. API keys are
**secret** settings: the value is stored server-side and never echoed back —
the input is masked with show/hide and copy affordances, and the API reports
only whether a key is set. Secret/provider changes apply after a restart.
Profile language/forced preferences (MAR-155) select the initial track
client-side; server-side selection is a future MAR-111 (burn-in) concern.
