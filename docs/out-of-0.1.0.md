# Out of 0.1.0

Status: 0.1.0 shipped on 2026-12-03; this remains the historical record of what was consciously deferred.

This is the public record of work consciously deferred from the 0.1.0 release.
Each item has a reason, an owner, and a decision date.

| Item | Why it is deferred | Owner | Decided |
|---|---|---|---|
| Onboarding journey polish | The 0.1.0 work focused on the server; onboarding follows in a later release. | Maintainer | 2026-12-03 |
| Web cleanup: per-feature hooks, Search page dialog, comment and documentation sweep | Follow-up quality work; no user-facing blocker for 0.1.0. | Maintainer | 2026-12-03 |
| Plugin and extension implementation | The extension seam is researched; the plugin SDK is a separate effort. | Maintainer | 2026-12-03 |
| Jellyfin compatibility adapter | 0.1.0 is native and web-first; no compatibility gateway. A future import or migration flow is a separate effort. | Maintainer | 2026-12-03 |
| Native clients | Client strategy is a future effort; no adapter is claimed. | Maintainer | 2026-12-03 |
| Real-device streaming validation | The validation matrix and pass criteria are documented; the runs are a post-release follow-up. | Maintainer | 2026-12-03 |
| Long-running soak test | A 24–72 hour mixed-workload run follows the release. | Maintainer | 2026-12-03 |
| Failure-injection on real network mounts | Hung network mounts, network partitions, and read-only or full disks need lab hardware; the harness rows that do not need it are covered. | Maintainer | 2026-12-03 |
| arm64 image | The published image is linux/amd64; arm64 needs an arm64 ffmpeg artifact. | Maintainer | 2026-12-03 |
| Auth and streaming self-review reports | The security and streaming checklists are post-release documentation. | Maintainer | 2026-12-03 |

## Backlog

All other backlog work is targeted at 0.2.0 unless explicitly claimed for 0.1.0.

## Event transport

Server-sent events remain the server-to-client transport. The events stream is
viewer-scoped and filters events per audience. WebSocket is not adopted for
0.1.0; an additive gateway is only justified when a feature needs
client-to-server realtime. tRPC and JSON-RPC are not transports and do not fit
the Rust/OpenAPI stack.

## No date-driven drop list

There is no target date and no cut order. A non-blocker is recorded here when
it is consciously deferred, with a reason, an owner, and a date. Blockers still
stop the tag.
