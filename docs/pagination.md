# Pagination in v0.6.0

Paths below are relative to `/api/v1`. The in-place changes are an explicit
M8 exception to the founding compatibility rule. The OpenAPI breaking-change
check remains enabled for human review.

## Contract

Use 20 rows by default and at most 100 per public page. Apply visibility,
filters and ordering before the SQL window. End the ordering with a unique
identity. Count the same filtered set only where the UI needs a total.
For offset queries, clamp negative offsets to zero and limits to 1–100.
Malformed numeric parameters fail extraction. An offset past the end returns
200 with an empty list. A client must keep its filters and sort fixed while
following a continuation. Concurrent edits can shift offsets; pages do not
represent a frozen snapshot.

Under ADR-070, prefer the returned opaque `next_cursor` on compound browse.
The cursor overrides `offset`. An invalid cursor or sort mismatch returns
422. The database fetches one extra row and encodes the last **returned**
row only if a successor exists. Offset-only sorts use the number of raw
rows consumed and `total`. Do not advance on failure.

For lists without a total, `PageWindow` supplies the offset and SQL lookahead
limit. Services call `PageWindow::finish` before enrichment to trim the
extra row and preserve continuation. `PageResponse` returns `items`, `offset`,
`limit`, `has_more`. The generated OpenAPI types define each item shape.
Marker status retains its counters and names its array `failed_seasons`.

## Inventory and rollout

| Surface | Window, ordering and web consumer |
| --- | --- |
| Library, genre, collection, person and favorites | `POST /browse` and `/browse/favorites`: cursor for a single supported sort, offset for compound or aggregate sorts. Kind and ID break ties. Web sends server filters and sort with each page. |
| `/search`, `/people`, saved playlist items | Offset and total. Search ranks by relevance, title, kind and ID; people use the requested sort then ID. Search tabs share one response. Saved lists use the compound engine. |
| Guest library and season items, artist and album tracks | Offset and total. Episodes and tracks break number ties with item ID. Guest keys include the token and scope. |
| `/shows`, `/artists`, `/artists/{id}/albums` | Former arrays now use bounded pages, ordered by title, name or year/title respectively, then ID. Artist detail pages its embedded albums and reports the full visible album count. Music grids append automatically. |
| `/libraries/{id}/markers-status` | Failed seasons were unbounded. Page by update time descending, show ID and season ID. The worker counters remain global. No current web listing. |
| `/downloads`, `/admin/downloads` | Former arrays now use bounded pages, newest first then ID. Apply grants and both item and show ratings before paging owner downloads. Downloads and Storage use explicit previous/next links. |
| `/sessions`, `/me/sessions` | Former arrays now use bounded pages ordered by creation time and ID descending. Admin Users reads `last_seen_at` aggregated per account. `/admin/sessions` remains a live playback snapshot capped at 50. |
| `/admin/jobs`, job runs and scheduled tasks | Jobs use offset and total, newest first then ID; filters stay server-side. Runs are recent history capped at 100 for jobs and 50 for scheduled tasks. Task kinds and registrations are configuration snapshots. |
| Media Health | `/admin/needs-review` and `/admin/enrichment/pending` use one-based pages and totals with ID tie-breakers. Needs-review rejects invalid page/limit with 422. Pending no longer treats zero as fetch-all. Filter-based bulk jobs select targets independently. Health summary buckets and duplicate review are bounded previews. |
| `/activity-feed` | Zero-based `page`, `per_page`, total; creation time and ID descending. Clamp before multiplying to avoid overflow. The bell reads page zero; Activity has explicit links. |

Roll out the query bounds, contract, consumers and generated types together.
Page replacement and cache restoration underpin automatic loading and
recovery. The only migration adds two session ordering indexes.

## Web behavior and checks

TanStack Query caches pages together by listing identity and history visit.
An explicit sort or filter change starts a fresh visit. A view change or
client-side search tab carries the visit over. A refresh rebuilds
the chain from the first page, so a shorter response replaces the old tail.
TanStack Router restores scroll on history navigation; a warm cache provides
the rows synchronously. Changing the listing selects a different cache key.
Explicit page links use one-based URL numbers. A refresh failure keeps
the current cards and offers a retry of the complete series, including
on a terminal page. An append retry uses the failed continuation instead.

Observe the footer while it is eligible to append. Allow one request at a
time and recheck visibility after success. Deduplicate by ID, fall back to
offset on a repeated cursor, stop on an empty page, and hide the footer at
the end. On failure, a ten-second append timeout, or two consecutive pages
without visible growth, require manual recovery. Keep the action reachable
by keyboard and assistive technology. Browsers without intersection
observation show the fallback immediately.

Verify SQL ordering and exact multiples, HTTP bounds, grants, generated
schema drift, four-to-three-to-two refetches, warm remount, obsolete queries,
concurrent triggers, timeout, retry, and keyboard-accessible pagination.
