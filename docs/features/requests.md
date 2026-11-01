# Media requests

The request inbox lets a standard user ask the server owner for a title that
is not in the library yet. It is a **wishlist**, not an acquisition pipeline:
Mariner never downloads or adds media on its own. The admin obtains the file,
scans it, and then marks the request `added`.

This feature is governed by **ADR-087** (requests are wishlist rows, never
catalog entries) and **ADR-079** (no ad-hoc background loops; any future
retry/cleanup work must be a declarative scheduler `Job`).

## User flow

1. **Requests** in the rail (or the mobile bottom nav) opens the page.
2. The page has two tabs:
   - **My requests** — the caller's own wishlist, newest first, with status
     and a **Withdraw** action while pending. A provider row whose key already
     resolves to a library entity the caller can see (notably a resolved
     `exists`/`Owned` request) also gets an **Open in library** link;
   - **Explore** — search the configured metadata providers across **All** /
     **Movies** / **TV shows** (default **All**, one request per search) and
     request a result.
3. The Explore search returns rich cards in the same request: poster, title,
   year, synopsis, media type, and a small accent **Owned** tag when the
   provider key already maps to a library entity the viewer can see. The
   provider name is not shown to requesters; the media type badge is the only
   badge after the title.
   Selecting a card opens a small note/send composer; closing it preserves the
   search results. There is no second preview fetch, and submitting re-fetches
   only the lightweight provider summary.
4. Explore results page locally at a fixed size (12 cards). **My requests**
   and the admin inbox page server-side with the shared Previous / Next
   footer. The submitted query, Explore type and page, and both list page
   numbers live in the URL, so reload/back-forward and tab switches preserve
   them.
5. Duplicate titles across providers are merged when the normalized title (or
   a localized alias the provider returns) and the release years match, so one
   work is one card.
6. A resolved request reads `Added!`, `Owned`, or `Declined`; `Declined` uses
   the error/danger chip, not a muted one.

### Manual fallback

Provider search is the primary path. When the provider path is **disabled,
failing, rate-limited, or unreachable**, the Explore tab shows a calm warning
and a manual form with:

- **Title** (required)
- **Info / description** (optional)

The manual form is intentionally **not** offered when a healthy search simply
returns no matches — in that case Explore shows “No matches” and asks for a
different search. A manual request is a first-class request row with the same
lifecycle; it simply has no provider snapshot.

## Admin flow

The admin rail opens **Requests** with a pending-count badge. The inbox has
tabs for `All / Waiting / Added / Declined / In library` and shows:

- provider rows: poster, title/year, the media type badge, provider synopsis;
- manual rows: title + the requester's description, a **Manual** badge;
- the requester's display name on one line (username in the hover title);
- the optional note;
- requested/resolved times in the same type scale;
- for provider rows, a small accent **Owned** badge when `provider_ids`
  already maps the provider key to a local item/show, and an **Open in
  library** action.

Column widths are fixed (request 42%, requested by 20%, requested 14%,
status 12%, actions 12%) so the requester and the actions never wrap, and
pending rows offer a compact one-row action group: **Find/Open**, **Mark
added**, **Mark exists**, **Decline**. The action labels are icon buttons with
tooltips/accessible names so the group never wraps across two rows.

| Action | Status | Meaning |
|---|---|---|
| **Mark added** | `added` | The admin added the file and scanned it |
| **Mark exists** | `exists` | The title was already in the library |
| **Decline** | `declined` | The admin will not add it |

A decline asks for confirmation. Concurrent admin actions are safe: the
update is conditional on `status = 'pending'`, so the second admin gets a
`409` and the inbox refetches.

## API summary

| Method | Path | Auth |
|---|---|---|
| `GET` | `/api/v1/requests/search?query=&media_type=` | user |
| `GET` | `/api/v1/requests?page=&per_page=` | user |
| `POST` | `/api/v1/requests` | user |
| `POST` | `/api/v1/requests/manual` | user |
| `DELETE` | `/api/v1/requests/{id}` | owner |
| `GET` | `/api/v1/admin/requests?status=&page=&per_page=` | admin |
| `GET` | `/api/v1/admin/requests/pending-count` | admin |
| `POST` | `/api/v1/admin/requests/{id}/resolve` | admin |

`GET /api/v1/requests/search` returns the provider's own search payload —
title, year, synopsis, poster, provider, media type — plus the viewer-scoped
`in_library` flag. Omitting `media_type` (or passing `all`) searches movies
and TV in one request. `POST /api/v1/requests` accepts only the selected
provider name/id and media type (plus an optional note). The server re-fetches
the provider's lightweight display summary and snapshots it; the client cannot
supply title, overview, poster, or any other provider field.

The summary is a single provider call (TMDb `movie/{id}` / `tv/{id}`, TVDb
`…/extended`) — never the credits/people enrichment fan-out. TMDb snapshots
therefore carry vote data only; their content rating needs a second
`release_dates` call and is left null rather than slowing the submit.

`GET /api/v1/admin/requests/pending-count` is the rail badge: one
covering-index count, never the full inbox list.

Both inbox reads populate `existing_entity_id` — the `media_items.id` or
`tv_shows.id` behind a provider request's key. On the caller's own list it is
resolved inside the caller's granted libraries (a standard user never receives
a link to an item they cannot see); the admin list is unrestricted. Create and
resolve responses return `null`, and manual rows never have one.

## Data and privacy

`media_requests` stores:

- `source` = `provider` | `manual`;
- for provider rows: `provider`, `provider_id`, `media_type`, title/year/
  overview/poster/runtime/release/rating snapshot;
- for manual rows: `title` and optional `description`;
- the requester, optional note, status, and resolution stamps.

Stored text is normalized: control characters, explicit bidi overrides and
zero-width marks are stripped (newlines survive, runs collapse to two) so a
requester cannot spoof the admin table. `poster_url` is kept only when it is a
bounded `https://` URL — the CSP already refuses non-https images, and every
inbox viewer's browser loads the snapshot image directly.

Requests are private to the requester; admins see all. There is no guest
request surface. The SSE/activity-feed events carry only request id, requester
id, and terminal status — never the title, description, note, poster, or
provider. The “Owned” tag / “In library” link is informational only, is
scoped to the viewer's grants on the user surface, and is never computed for
manual requests.

## Deliberate v1 limits

- **No per-user limits**: no request quota, no pending cap, no duplicate
  guard, no per-user provider-search rate limit. Input-size validation and the
  provider gateway's existing pacing remain.
- Manual requests are the provider-unavailable fallback in the UI. The server
  accepts the manual shape at any time because outage history is not
  verifiable after the fact.
- No background job runs for requests. A future retry/notification/cleanup
  job must be added through `services/ops/scheduler/builtins.rs` (ADR-079).
- The Explore tab currently starts with the provider search. A sectioned
  discovery home (trending/popular/upcoming) is a follow-up because it needs
  a provider discovery capability, not just search; see **MAR-164**.
