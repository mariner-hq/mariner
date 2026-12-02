# Realtime events (SSE)

Mariner has two server-to-client event streams:

| Stream | Endpoint | Audience | Purpose |
|---|---|---|---|
| Viewer events | `GET /api/v1/events` | Authenticated; server filters every event | Live invalidation hints for the signed-in viewer |
| Party room | `GET /api/v1/parties/{id}/events` | Current party participants only | Room state, transport, chat, and the seat liveness signal |

Both are `text/event-stream` (server-sent events). There is **no client-to-server
message channel**; commands and mutations stay on the REST API. A client that
cannot consume SSE can poll the REST endpoints instead — events are
optimizations, never the source of truth.

## The contract

- Each frame is `event: <name>` plus `data: <json>`. The JSON repeats the name
  under `"event"` so it is self-describing in logs and webhook bodies.
- Events are **invalidation hints**, not a durable log. On every (re)connect,
  refetch the authoritative REST snapshot for the data you render. A missed
  hint costs latency, not correctness.
- The server may close a stream after a lag error (`event: error`). Reconnect
  and refetch.
- The server does not currently implement `Last-Event-ID` replay. Do not
  assume gap-free delivery.
- The viewer stream admits at most 64 concurrent subscribers, and at most 8
  per account. At either cap it answers `503` with `Retry-After: 5`, so one
  signed-in account cannot deny events to every other viewer.
- Party room connections are the seat's liveness signal: opening one arms the
  seat; closing it starts the 30 s disconnect grace. Never reconnect by
  POSTing join — reconnect the stream.

## Audience and authorization

Every event carries a server-side audience, and the server filters per
connection. The default for a new event is admin-only.

| Audience | Delivered to |
|---|---|
| `Admin` | Admins only |
| `Authenticated` | Any signed-in user |
| `User(id)` | Exactly that user |
| `Party(id)` | Only the per-party room channel (never the viewer stream) |

Today all domain events are admin-only except the party presence hints
(`party.created` / `party.ended`), which are authenticated, and
`download.updated`, which is `User(owner)` — the signed-in account that owns
the download row. The generated `DomainEventName`, `PartyEventName`, and
`PresenceEventName` unions in the OpenAPI spec are the authoritative name
lists; `web/src/lib/events.ts` and the party types consume them. Presence hints
(`party.created` / `party.ended`) have their own union because they are not
room-channel events.

Presence payloads deliberately omit the item id: a non-member may receive the
hint without holding a grant for the item. The grant-filtered party list
remains the only source of item identity.

`download.updated` is likewise payload-minimal: `download_id`, `status`, an
optional `progress` snapshot (`done`/`total`/`unit`/`rate`/`percent`), and
optional `waiting_reason`/`file_size`/`error`. It carries no media path, title
or owner identity — the audience alone selects the recipient — and is
published on admission, on preparation progress (coalesced to the queue's 1/s
persistence), on `ready`/`failed`/`cancelled`, and when a row disappears to
retention or expiry (reported as `cancelled`; refetch to confirm the row is
gone).

`job.updated` is the admin queue equivalent: `job_id`, catalog `kind`,
`status`, `attempts`/`interruptions`, numeric `progress`, and
`waiting_reason`; never a subject title/path or owner identity. It is published
on enqueue, claim, the throttled ≤1/s progress write, waiting/retry, cancel
request, and terminal verdict.

Both are live-state hints, not audit facts. The activity-feed subscriber skips
their transient (`queued`/`running`/`waiting`/`preparing`) transitions and
records only terminal ones; webhooks follow the same rule, so a 1/s progress
tick cannot flood the feed or a configured endpoint. The terminal transition is
still persisted and dispatched.

## Event catalog

Viewer stream (`DomainEventName`):

| Name | Audience today | Use |
|---|---|---|
| `scan.started`, `scan.walk_progress`, `scan.completed` | Admin | Scan lifecycle |
| `probe.batch_progress`, `enrichment.progress` | Admin | Background pool progress |
| `trickplay.generated`, `trickplay.failed`, `trickplay.batch_progress` | Admin | Trickplay work |
| `item.metadata_updated` | Admin | Metadata changed |
| `download.updated` | `User(owner)` | The owner's offline download changed (queued/waiting/preparing/ready/failed/cancelled) |
| `library.scanned` | Admin | Scan summary |
| `settings.updated`, `scan_schedule.updated`, `scheduled_task.updated` | Admin | Admin state changed |
| `job.updated` | Admin | On-demand queue lifecycle: enqueue, claim, throttled progress, waiting/retry, cancel request, terminal verdict |
| `session.revoked`, `backup.created`, `backup.restored`, `stream.started` | Admin | Ops audit |
| `party.created`, `party.ended` | Authenticated | Party discovery/teardown hint |

Party room (`PartyEventName`): `party.updated`, `party.transport`,
`party.live`, `party.chat`, `party.ended`.

## Client recipes

| Platform | Recommended client |
|---|---|
| Browser / Electron / Tauri / TV web app | Native `EventSource` |
| Android / Android TV | OkHttp `okhttp-sse` |
| iOS / iPadOS / tvOS / macOS | `URLSession.bytes(for:)` + a small SSE parser, or a Swift EventSource package |
| Roku OS 16+ | `roUrlTransfer.AsyncGetSSEvents()` with `SSELastEventId()` |
| Roku older / consoles / constrained SDKs | Streaming HTTP + parser if available; otherwise poll the REST endpoints |
| Backgrounded mobile/TV | Platform push (APNs/FCM/Web Push) + REST sync — no long-lived socket survives OS suspension |

SSE is ordinary HTTP, so it inherits HTTP/2 and HTTP/3 multiplexing. Over
HTTP/1.1, browsers cap concurrent connections per origin (six), so share one
`EventSource` per tab/worker rather than opening one per component.

## Proxies

Any proxy in front of the server must not buffer the stream. nginx needs
`proxy_buffering off` (the example config already does this); Caddy and Traefik
handle SSE by default. Keep-alive comments every ~15 s stop idle proxy
timeouts. See [remote access](../remote-access.md).

## Why SSE, not WebSocket

The current product needs server-to-client hints only. SSE gives HTTP auth,
proxy compatibility, automatic reconnect, and a simpler client contract than a
custom WebSocket protocol. A WebSocket gateway would still need per-viewer
authorization, reconnect, and backpressure; it is justified only when a
feature needs low-latency client-to-server messages or one multiplexed channel.
See ADR-106.
