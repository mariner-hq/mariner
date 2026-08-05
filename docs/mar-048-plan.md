# MAR-048: Webhooks / Activity Feed — Implementation Plan

Last updated: 2026-08-05

---

## 1. Background

Mariner already has an in-process `EventBus` (ADR-025) with a single subscriber
(`LoggingSubscriber`) that downcasts and logs every domain event. The
`EventBus` is wired into `AppState` and accessible to all handlers.

MAR-048 builds on that foundation: it adds three new subscribers and one new
endpoint, turning the bus into a shared real-time infrastructure that multiple
backlogged features (party mode MAR-049, presence MAR-058, Chromecast MAR-075,
activity-feed display) can consume without each one inventing its own
notification mechanism.

- **Task:** `.agents/tasks.md` lines 78–153
- **Dependencies:** none (EventBus, admin-role gating from MAR-034 — both shipped)

---

## 2. Current State

### 2.1 EventBus Architecture Today

```mermaid
sequenceDiagram
    participant S as Scanner / Enrichment
    participant B as EventBus
    participant L as LoggingSubscriber

    S->>B: publish(LibraryScanned)
    B->>L: handle(event) — synchronous, on publisher's task
    L->>L: downcast → tracing::info!
```

- `EventBus` lives in `crates/core/src/events.rs`. It is `Clone` (subscribers
  are `Arc`'d), so both the scanner and `AppState` hold a handle to the same bus.
- `LoggingSubscriber` is in `crates/api/src/events.rs` and implements
  `EventSubscriber` with `interested_in` returning `true` for everything.
- `AppState::new()` at `crates/api/src/lib.rs:317` creates a bus and registers
  `LoggingSubscriber`.
- `main.rs` (line 53–98) creates an empty `EventBus` before `AppState::new()`,
  passes it to the enrichment service builder, then overwrites
  `AppState.events` with that bus — so only the bus created in `main.rs` is the
  running one (**regardless of `AppState::new` registering its own
  LoggingSubscriber**). New subscribers MUST be registered on the bus in
  `main.rs`, before the `state.events = events` assignment on line 98.

### 2.2 Existing Event Types

| Event | `event_name()` | published by |
|---|---|---|
| `LibraryScanned` | `"library.scanned"` | `ScanService` |
| `ItemMetadataUpdated` | `"item.metadata_updated"` | `EnrichmentService` |
| `BulkEnrichmentProgress` | `"enrichment.progress"` | `EnrichmentService` |
| `ProbeBatchProgress` | `"probe.batch_progress"` | `ProbeService` |
| `StreamStarted` | `"stream.started"` | stream routes |

These five are the event catalog for v1. The task's "new item added" example is
illustrative — no new event types are required for this task (items added during
scan are aggregated into `LibraryScanned`).

### 2.3 Relevant ADRs

| ADR | Constraint |
|---|---|
| ADR-006 | `thiserror` in core, `anyhow` → `ApiError` at the boundary |
| ADR-011 | Retention policy must be stated explicitly |
| ADR-013 | Tests mandatory |
| ADR-014 | Repository pattern — one module per table, no raw SQL outside `models/` |
| ADR-016 | Blocking/outbound work in handlers must use `spawn_blocking` |
| ADR-021/022/027 | `api` → `services` → `models` — services own business rules |
| ADR-023 | Model modules: `model.rs` (types) + `repo.rs` (queries) + `tests.rs` |
| ADR-025 | EventBus — in-process, subscribers run on publisher's task, must contain errors |
| ADR-026 | Id newtypes are opaque — `new()`/`parse_str()` only |

---

## 3. Goal

### 3.1 Target Behavior (Acceptance Criteria)

1. **SSE endpoint** (`GET /api/v1/events`): a connected client receives every
   domain event as an SSE message, with `event:` set to the event name and
   `data:` containing the JSON-serialized event.

2. **Webhook subscriber**: when an event is published, the subscriber queries
   all admin-defined webhook configs whose `event_types` include the event name,
   then spawns an async task per webhook URL that POSTs the event JSON. On
   failure, the task retries up to 3 times (exponential backoff: 1s → 4s →
   16s) then logs and drops. Failures never block or degrade the publisher.

3. **Activity-feed subscriber**: persists every event to an `activity_feed`
   table (event name + JSON data + timestamp). A query endpoint returns
   paginated recent events. A background cleanup task prunes events older than
   30 days or beyond a hard cap of 10,000 rows.

4. **Admin webhook config CRUD**: `POST/GET/DELETE /api/v1/webhooks` —
   admin-only. Each config specifies a URL + a list of event type names to
   subscribe to. Deleted configs stop delivering immediately.

5. **LoggingSubscriber unchanged** — the three new subscribers are additive.

### 3.2 Non-Goals

- Guaranteed-durable webhook queueing (fire-and-forget with bounded retry only)
- Per-event webhook payload templating (fixed JSON shape per event type, v1)
- Replay of historical events over SSE (SSE is live-only; activity-feed handles
  history)
- New event types (the existing five are the initial catalog)
- Per-user or per-library event filtering (full-firehose for v1)

---

## 4. Proposed Solution

### 4.1 Architecture Overview

```mermaid
flowchart TD
    P[Publisher\nscanner/enrichment/stream] -->|publish| EB[EventBus]

    EB --> LS[LoggingSubscriber]
    EB --> SS[SseSubscriber]
    EB --> WS[WebhookSubscriber]
    EB --> AF[ActivityFeedSubscriber]

    SS -->|JSON string| BC[(tokio::sync::broadcast\ncapacity: 1024)]
    BC --> C1[SSE client 1]
    BC --> C2[SSE client 2]
    BC --> CN[SSE client N]

    WS -->|query configs| DB[(SQLite)]
    WS -->|tokio::spawn| W1[POST → webhook URL 1\nretry ×3]
    WS -->|tokio::spawn| W2[POST → webhook URL 2\nretry ×3]

    AF -->|INSERT| AFDB[(activity_feed table)]

    BG[Background task] -->|DELETE expired| AFDB
```

### 4.2 New Database Tables

**Migration `20260805000001_activity_feed.sql`:**

```sql
CREATE TABLE activity_feed (
    id          TEXT PRIMARY KEY NOT NULL,
    event_name  TEXT NOT NULL,
    event_data  TEXT NOT NULL,       -- JSON blob
    created_at  INTEGER NOT NULL    -- unix seconds
);

CREATE INDEX idx_activity_feed_created_at ON activity_feed(created_at);
```

**Migration `20260805000002_webhook_configs.sql`:**

```sql
CREATE TABLE webhook_configs (
    id          TEXT PRIMARY KEY NOT NULL,
    url         TEXT NOT NULL,
    event_types TEXT NOT NULL,       -- JSON array, e.g. '["library.scanned","stream.started"]'
    created_by  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL,
    enabled     INTEGER NOT NULL DEFAULT 1  -- boolean
);

CREATE INDEX idx_webhook_configs_event_enabled ON webhook_configs(enabled);
```

### 4.3 Crate Assignments

| Component | Crate | Rationale |
|---|---|---|
| `Serialize` derives on event types + `ScanReport`/`ScanIssue` | `mariner-core` | events module lives here; serde already a dep |
| Event serialization helper | `mariner-core` | shared by all three subscribers |
| `activity_feed` model + repo | `mariner-core` | ADR-014 — table lives in `models/` |
| `webhook_config` model + repo | `mariner-core` | ADR-014 |
| `ActivityFeedService` | `mariner-core` | ADR-027 — service layer for insert/query/prune |
| `WebhookService` | `mariner-core` | config CRUD + HTTP dispatch (reqwest is in core) |
| `SseSubscriber` | `mariner-core` | implements `EventSubscriber`; serializes → broadcast |
| `WebhookSubscriber` | `mariner-core` | implements `EventSubscriber`; spawns HTTP POST |
| `ActivityFeedSubscriber` | `mariner-core` | implements `EventSubscriber`; persists to DB |
| SSE endpoint (`GET /api/v1/events`) | `api` | Axum SSE handler; reads from broadcast `Sender` |
| Webhook config endpoints | `api` | Axum handlers → `WebhookService` |
| Activity feed endpoint | `api` | Axum handler → `ActivityFeedService` |
| Broadcast channel wiring | `api` + `mariner` | created in `main.rs`; `Sender` clone stored in `AppState` |
| Background cleanup | `mariner` | `tokio::spawn` loop (same pattern as Downloads) |

### 4.4 New Files

```
crates/core/src/
  events/
    serialization.rs          -- serialize_event(&dyn DomainEvent) -> Option<Value>
  models/
    activity_feed/
      mod.rs
      model.rs                -- ActivityFeedEntry struct
      repo.rs                 -- insert, find_recent, delete_expired
      tests.rs
    webhook_config/
      mod.rs
      model.rs                -- WebhookConfig struct + NewWebhookConfig input
      repo.rs                 -- insert, find_all, find_enabled_for_event, delete
      tests.rs
  services/
    activity_feed.rs          -- ActivityFeedService (insert, list, prune)
    webhook.rs                -- WebhookService (CRUD + dispatch with retry)
  events/
    activity_feed_subscriber.rs
    sse_subscriber.rs
    webhook_subscriber.rs

crates/api/src/
  routes/
    activity_feed.rs          -- GET /api/v1/activity-feed
    events.rs                 -- GET /api/v1/events (SSE)
    webhooks.rs               -- POST/GET/DELETE /api/v1/webhooks
```

### 4.5 Modifications to Existing Files

| File | Change |
|---|---|
| `crates/core/src/events.rs` | Add `Serialize` derive to all 5 event structs + `ScanReport`/`ScanIssue`; re-export subscribers |
| `crates/core/src/scanner/service.rs` | Add `Serialize` derive to `ScanReport`, `ScanIssue` |
| `crates/core/src/services/mod.rs` | Register `activity_feed`, `webhook` modules; export `ActivityFeedService`, `WebhookService` |
| `crates/core/src/models/mod.rs` | Register `activity_feed`, `webhook_config` modules |
| `crates/core/src/models/error.rs` | Add `WebhookConfigNotFound`, `ActivityFeedEntryNotFound` variants |
| `crates/core/src/lib.rs` | Export new service types |
| `crates/api/src/lib.rs` | Add `event_broadcast: tokio::sync::broadcast::Sender<String>` to `AppState`; add `FromRef` impl |
| `crates/api/src/routes/mod.rs` | Add `activity_feed`, `events`, `webhooks` sub-routers |
| `crates/api/src/error.rs` | Add `From<WebhookServiceError>`, `From<ActivityFeedServiceError>` for `ApiError` |
| `crates/mariner/src/main.rs` | Create broadcast channel; register all three subscribers + LoggingSubscriber on the bus before L98; spawn background cleanup |
| `.agents/context.md` | Update with new subscribers, SSE endpoint, retention policy |

### 4.6 Config: No New TOML Section

Webhook config is admin-managed CRUD — no `[webhooks]` section in
`mariner.toml`. The activity-feed retention policy uses hardcoded constants
matching the existing pattern (HLS segment TTL, download expiry):

```rust
const ACTIVITY_FEED_RETENTION_DAYS: i64 = 30;
const ACTIVITY_FEED_MAX_ROWS: i64 = 10_000;
const BROADCAST_CHANNEL_CAPACITY: usize = 1024;
const WEBHOOK_MAX_RETRIES: u32 = 3;
const WEBHOOK_RETRY_BASE_DELAY_SECS: u64 = 1;
```

No new entries needed in `MARINER_ENV_VARS` or `mariner.toml.example`.

### 4.7 Event Serialization Approach

All five event types + `ScanReport`/`ScanIssue` gain `#[derive(Serialize)]`.
The serialization helper `serialize_event()` downcasts to each known concrete
type and calls `serde_json::to_value()`. This avoids adding `Serialize` to the
`DomainEvent` trait (which would break object safety of `as_any()`).

```rust
pub fn serialize_event(event: &dyn DomainEvent) -> Option<serde_json::Value> {
    if let Some(e) = event.as_any().downcast_ref::<LibraryScanned>() {
        return serde_json::to_value(e).ok();
    }
    // ... same for the other four types
    None
}
```

### 4.8 Webhook Delivery with Bounded Retry

```mermaid
sequenceDiagram
    participant B as EventBus
    participant WS as WebhookSubscriber
    participant DB as SQLite
    participant H as HTTP endpoint

    B->>WS: handle(event)
    WS->>DB: find_enabled_for_event(event_name)
    DB-->>WS: [config1, config2]
    loop per config
        WS->>WS: tokio::spawn(async { deliver(config, event_json) })
end

    Note over WS,H: spawned task
    loop try ≤3
        WS->>H: POST config.url + event_json
        alt success
            H-->>WS: 2xx
        else failure
            WS->>WS: backoff sleep
        end
    end
    WS->>WS: tracing::warn!("webhook delivery failed after {n} retries")
```

- Each delivery is a `tokio::spawn`'d task — the publisher is never blocked.
- Retry backoff: 1s → 4s → 16s (exponential, capped at 3 attempts).
- A non-2xx response or connection error counts as a failure.
- After `WEBHOOK_MAX_RETRIES` failures, the event is dropped and logged at warn.

### 4.9 SSE Subscriber & Broadcast Channel

The broadcast channel is a single `tokio::sync::broadcast::Sender<String>`,
created in `main.rs`. The `SseSubscriber` receives a clone and pushes JSON
strings on every event. The `GET /api/v1/events` handler receives a clone from
`AppState` and calls `.subscribe()` to obtain a receiver for each connected
client.

- Channel capacity: 1024. Slow clients that lag beyond capacity get
  `RecvError::Lagged` — the SSE stream ends with an error comment (the client
  knows to reconnect). This is the standard Axum SSE pattern.
- The `Sender` is stored in `AppState` and extracted via `State<Sender<String>>`
  using an `FromRef<AppState>` impl.
- The subscriber is registered on the `EventBus` in `main.rs` alongside the
  others.

SSE wire format:
```
event: library.scanned
data: {"event":"library.scanned","library_id":"...","report":{...}}

event: stream.started
data: {"event":"stream.started","user_id":"...","item_id":"...","position_seconds":0.0}
```

### 4.10 Background Cleanup

```rust
tokio::spawn(async move {
    let interval = Duration::from_secs(3600); // hourly
    loop {
        tokio::time::sleep(interval).await;
        match feed_service.prune_expired().await {
            Ok(0) => {}
            Ok(n) => tracing::debug!("pruned {n} expired activity-feed entries"),
            Err(e) => tracing::warn!("activity-feed cleanup error: {e}"),
        }
    }
});
```

Same pattern as download cleanup in `main.rs` L84-96.

### 4.11 API Endpoints Summary

| Method | Path | Auth | Description |
|---|---|---|---|
| `GET` | `/api/v1/events` | session | SSE stream of all domain events |
| `POST` | `/api/v1/webhooks` | admin | Create webhook config (`{url, event_types}`) |
| `GET` | `/api/v1/webhooks` | admin | List all webhook configs |
| `DELETE` | `/api/v1/webhooks/{id}` | admin | Delete a webhook config |
| `GET` | `/api/v1/activity-feed` | session | Paginated recent activity (query: `?page=&per_page=`) |

---

## 5. Alternatives Considered

### 5.1 Channel-per-event-type vs single-channel

**Single channel, chosen.** One `broadcast::Sender<String>` with a capacity of
1024. Simpler wiring, one SSE endpoint, and the event name is carried in the
JSON payload + SSE `event:` field. Channel-per-event-type would require N
endpoints or a custom protocol; rejected as over-engineering for v1.

### 5.2 Serialize trait on DomainEvent vs downcast helper

**Downcast helper, chosen.** Adding `Serialize` as a supertrait on `DomainEvent`
would break object safety for `as_any()` or require `erased-serde` — unnecessary
complexity. The downcast chain in a single `serialize_event()` helper is
equivalent to what `LoggingSubscriber` already does and only needs updating when
a new event type is added.

### 5.3 Webhook dispatch in api crate vs core crate

**Core, chosen.** `reqwest` already lives in `mariner-core` (not in `api`). The
webhook subscriber implements `EventSubscriber` (a core trait) and makes
outbound HTTP calls — there's no HTTP-framework dependency (Axum/Actix), so it
fits the "runtime-agnostic where possible" rule for core.

---

## 6. Testing Plan

### Integration Tests (in `api` crate)

| Test | What it pins |
|---|---|
| `sse_delivers_published_event_to_connected_client` | Full stack: publish event → SSE subscriber → broadcast → SSE handler → client receives |
| `sse_handles_no_subscribers_gracefully` | Publish event with no SSE clients connected — no panic, no error |
| `sse_client_recovers_from_lag` | Exceed channel capacity — client gets `Lagged`, stream ends cleanly |
| `webhook_config_crud_admin_only` | Standard user gets 403 on POST/GET/DELETE webhooks |
| `webhook_config_create_validates_url` | Reject empty URL → 422 |
| `webhook_subscriber_delivers_to_configured_url` | Mock HTTP server receives POST with correct event JSON |
| `webhook_subscriber_retries_on_failure` | Mock returns 500 — subscriber retries up to 3 times |
| `webhook_subscriber_stops_after_max_retries` | Mock always fails — after 3 attempts, event is dropped (logged) |
| `activity_feed_persists_and_queries` | Publish event → query feed endpoint → returned in paginated results |
| `activity_feed_prune_enforces_retention` | Insert old event (>30d) → run prune → event gone from query |

### Unit Tests (in `core` crate)

| Test | What it pins |
|---|---|
| `serialize_event_all_five_types` | Each event type round-trips through `serialize_event` → valid JSON |
| `serialize_event_unknown_type` | Unknown event returns `None` |
| `webhook_config_repo_crud` | Insert, find by id, find enabled for event, delete |
| `activity_feed_repo_crud` | Insert, find recent (pagination), delete expired (retention cap) |
| `webhook_service_deliver_success_and_failure` | Mock reqwest client: 200 → success; 500 → retry → fail |

---

## 7. Rollout and Risk

### Backward Compatibility

- **No breaking changes.** All additions are additive: new tables, new
  subscribers, new endpoints.
- **Existing `LoggingSubscriber` is untouched.**
- **`Serialize` derives on existing types** — purely additive (serde is already
  a dep). No change to the public API of event types.
- **No config file changes needed** — no TOML section, no env vars.

### What Could Go Wrong

1. **Webhook delivery stalls the EventBus.** Mitigated by spawning a
   `tokio::spawn` for each delivery — the subscriber's `handle()` returns
   immediately after spawning tasks.

2. **Broadcast channel overflow on slow SSE clients.** Mitigated by a 1024
   capacity buffer + documented reconnect-on-lag behavior. In practice, 1024
   events is minutes of headroom.

3. **Activity feed unbounded growth.** Mitigated by hourly background prune
   (30-day retention + 10,000-row cap). Startup cost is one DELETE query.

4. **Webhook URLs point to internal endpoints.** The task explicitly states
   admin-only configuration — an admin can already access the database and
   modify server files, so this is not a new attack surface.

### Revert Path

Drop the two migration files, remove the three subscribers from `main.rs`,
delete the three route modules. No data loss risk (activity_feed is
non-critical log data; webhook_configs are admin-managed and easily
re-created).

---

## 8. Estimates

| Phase | LoC delta | Effort | Notes |
|---|---|---|---|
| 1. Serialize derives + helper | ~+30 / -0 | 15 min | Just `#[derive(Serialize)]` on 5 events + ScanReport/ScanIssue + 1 helper fn |
| 2. Migrations | ~+25 / -0 | 10 min | Two `CREATE TABLE` + indexes |
| 3. Models + repos (activity_feed + webhook_config) | ~+220 / -0 | 1.5 hr | ADR-023 pattern: model.rs + repo.rs + mod.rs + tests.rs × 2 tables |
| 4. Core services (ActivityFeedService + WebhookService) | ~+200 / -0 | 2 hr | WebhookService has the retry logic; ActivityFeedService has the prune logic |
| 5. Subscribers (SseSubscriber + WebhookSubscriber + ActivityFeedSubscriber) | ~+100 / -0 | 1 hr | Simple: each does one thing; event serialization is shared |
| 6. API routes (events + activity_feed + webhooks) | ~+180 / -0 | 1.5 hr | SSE handler + CRUD handlers + paginated feed query; DTOs + OpenAPI tags |
| 7. Wiring (AppState, main.rs, lib.rs, mod.rs) | ~+60 / -10 | 30 min | Broadcast channel, subscriber registration, background cleanup spawn |
| 8. Integration tests | ~+250 / -0 | 2 hr | 7 integration tests + 5 unit tests |
| **Total** | **~+1065 / -10** | **~1 day** | |

Complexity: **Medium** — the SSE broadcast channel wiring and webhook retry
logic are the only non-trivial pieces; everything else follows well-established
patterns (ADR-014 repos, ADR-027 services, Axum handlers).
