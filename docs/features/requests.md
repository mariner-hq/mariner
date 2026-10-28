# Media requests

The request inbox lets a standard user ask the server owner for a title that
is not in the library yet. It is a **wishlist**, not an acquisition pipeline:
Mariner never downloads or adds media on its own. The admin obtains the file,
scans it, and then marks the request `added`.

This feature is governed by **ADR-087** (requests are wishlist rows, never
catalog entries) and **ADR-079** (no ad-hoc background loops; any future
retry/cleanup work must be a declarative scheduler `Job`).

## User flow

1. **Requests** in the rail (or the mobile bottom nav) opens the user inbox.
2. **Request something** opens a dialog:
   - pick **Movies** or **TV shows**;
   - search the configured metadata providers;
   - pick a result and preview the server-fetched snapshot (poster, title,
     year, overview, runtime, rating where available);
   - add an optional note and send.
3. The inbox lists the caller's own requests, newest first, with status and a
   **Withdraw** action while the request is still pending.
4. A resolved request reads `Added!`, `Already in the library`, or
   `Declined`.

### Manual fallback

Provider search is the primary path. When the provider path is **disabled,
failing, rate-limited, or unreachable**, the dialog shows a calm warning and
a manual form with:

- **Title** (required)
- **Info / description** (optional)

The manual form is intentionally **not** offered when a healthy search simply
returns no matches — in that case the dialog shows “No matches” and asks for a
different search. A manual request is a first-class request row with the same
lifecycle; it simply has no provider snapshot.

## Admin flow

The admin rail opens **Requests** with a pending-count badge. The inbox has
tabs for `All / Waiting / Added / Declined / In library` and shows:

- provider rows: poster, title/year, provider, media type, provider synopsis;
- manual rows: title + the requester's description;
- the requester (display name + username);
- the optional note;
- requested/resolved times;
- for provider rows, an **In library** link when `provider_ids` already maps
  the provider key to a local item/show.

Pending rows offer exactly three actions:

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
| `GET` | `/api/v1/requests/preview?provider=&provider_id=&media_type=` | user |
| `GET` | `/api/v1/requests?page=&per_page=` | user |
| `POST` | `/api/v1/requests` | user |
| `POST` | `/api/v1/requests/manual` | user |
| `DELETE` | `/api/v1/requests/{id}` | owner |
| `GET` | `/api/v1/admin/requests?status=&page=&per_page=` | admin |
| `POST` | `/api/v1/admin/requests/{id}/resolve` | admin |

`POST /api/v1/requests` accepts only the selected provider name/id and media
type (plus an optional note). The server fetches the provider details and
snapshots them; the client cannot supply title, overview, poster, or any other
provider field.

## Data and privacy

`media_requests` stores:

- `source` = `provider` | `manual`;
- for provider rows: `provider`, `provider_id`, `media_type`, title/year/
  overview/poster/runtime/release/rating snapshot;
- for manual rows: `title` and optional `description`;
- the requester, optional note, status, and resolution stamps.

Requests are private to the requester; admins see all. There is no guest
request surface. The SSE/activity-feed events carry only request id, requester
id, and terminal status — never the title, description, note, poster, or
provider. The admin inbox's “In library” link is informational only and is not
computed for manual requests.

## Deliberate v1 limits

- **No per-user limits**: no request quota, no pending cap, no duplicate
  guard, no per-user provider-search rate limit. Input-size validation and the
  provider gateway's existing pacing remain.
- Manual requests are the provider-unavailable fallback in the UI. The server
  accepts the manual shape at any time because outage history is not
  verifiable after the fact.
- No background job runs for requests. A future retry/notification/cleanup
  job must be added through `services/ops/scheduler/builtins.rs` (ADR-079).
