# Mariner Documentation

Everything you need to run, build against, and contribute to Mariner.
Pick your role:

---

## 🖥️ I want to run Mariner

| Doc | What it covers |
|---|---|
| [Deployment](deployment.md) | Docker image **or** single binary -- choose your path, config reference, volumes, GPU passthrough, the ffmpeg decision |
| [Recovery runbook](runbook/recovery.md) | Backup, verify, restore, and recover the database: RPO/RTO, the restart-required marker, corrupt-DB steps |
| [Remote access](remote-access.md) | Decision tree: reverse proxy (Caddy/nginx/Traefik), Cloudflare Tunnel, direct TLS, `trusted_proxies` |
| [Benchmarks](benchmarks.md) | Measured scan/enrichment throughput vs the north-star targets, plus the O4 playback/seek/memory/error-budget targets and how each one is measured |
| [OpenTelemetry traces](telemetry.md) | Optional `telemetry` feature: OTLP/HTTP export, `[telemetry]` config, span/attribute contract, cost when enabled |

**First run:** start the server (see Deployment), then create the admin
account with `POST /api/v1/auth/register` -- the exact curl is in the
[README quickstart](../README.md). Then open `http://localhost:7797/` and
sign in with the web UI (MAR-074 -- login shell; feature pages pending
design).

## 🧑‍💻 I'm building a client

| Doc | What it covers |
|---|---|
| [API getting-started](api-getting-started.md) | Auth (sessions, cookies, OIDC), pagination, list → browse → stream walkthrough, versioning stance |
| [Realtime events](api/events.md) | SSE endpoints, audience filtering, reconnect/snapshot semantics, event catalog, and per-platform client recipes |
| OpenAPI spec | The live spec at `GET /api/v1/openapi.json` (interactive: `GET /api/v1/docs`) |

The versioning commitment: **additive changes are safe within `/api/v1`**;
breaking changes require a version bump.

## 🔧 I'm contributing to the codebase

| Doc | What it covers |
|---|---|
| [Architecture](architecture.md) | The system's stable shape: crate layout, ERD, data flows, config resolution, error mapping, repository pattern |
| [Metadata providers](metadata-provider.md) | The provider universe -- verified limits, what ships, what's deferred, and why |
| [Features](features/) | Deep-dives that go beyond the API spec: [user profiles & preferences](features/user-profiles.md), [theming & personas](features/theming.md), [parental controls](features/parental-controls.md), [guest sharing](features/guest-sharing.md), [trickplay thumbnails](features/trickplay.md), [subtitles](features/subtitles.md), [skip intro/credits markers](features/markers.md), [watch-together party mode](features/party-mode.md), [admin panel](features/admin-panel.md) |
| [Streaming capabilities](streaming-capabilities.md) | Playback reference: library census, the direct/remux/HLS decision layer, hardware decode × codec matrix, streaming options, gaps |
| [Streaming validation](features/streaming-validation.md) | How the streaming-capabilities claims were verified: the AV1 forced-VAAPI result, the no-probe items decomposed, census corrections |
| [Device & client matrix](features/device-matrix.md) | T10 real-device coverage plan: rows/columns, per-cell pass criteria, recorded-result format + helper, and the honest current state (0 pass, 14 blocked, 42 not-run) |
| [Chaos / failure-injection harness](chaos.md) | The R5 matrix: shutdown reaping, SIGKILL tombstoning, source unlink, stalled readers, write-burst backpressure, 20-disconnect leaks; run policy and the FUSE/hardware gaps |
| [Testing & test-depth tooling](testing.md) | Nextest (`cargo test` fallback), scheduled non-gating Miri, and report-only criterion benchmarks: what runs on PRs vs scheduled, crate exclusions, baseline format |
| [Plugin seam research](architecture/plugin-seam-research.md) | Research-only input to the separate plugin SDK effort; no implementation in 0.1.0 |
| [Jellyfin comparison](architecture/jellyfin-comparison.md) | Where Jellyfin is stronger, where Mariner is, and the deferred import/migration plan; no compatibility layer |
| [Security threat model](security/threat-model.md) | Assets, trust boundaries, adversaries, controls, review triggers |
| [Out of 0.1.0](out-of-0.1.0.md) | The public record of conscious deferrals and the cut order |
| [CONTRIBUTING](../CONTRIBUTING.md) | Licensing, the ADR process, mandatory tests, doc-sync rules |

Tracked task history lives in `.agents/tasks/` and `.agents/decisions/` (ADRs);
`.agents/context.md` is agent-local and gitignored. Working plans (gitignored, local only) live in
[`plans/`](plans/); plans of shipped tasks are in
[`plans/archive/`](plans/archive/).

---

## How this tree stays unbloated (ADR-012)

- `architecture.md` documents the system's **stable shape** -- schema,
  flows, config, errors, repos. It does **not** accumulate feature-history
  sections.
- A feature gets prose only where its readers look: API surface → OpenAPI +
  the getting-started guide; deployment → `deployment.md`; config →
  `mariner.toml.example`; deep technical write-ups → a doc in
  [`features/`](features/), linked from this index.
- **Ship a feature → update this index** if you added or moved any doc.
- **Comment-only sweeps are provable:** run
  `python3 scripts/comment-audit.py --verify <base>`. The default/`--json`
  census tracks comment density per directory; dangling task/plan identifiers
  in comments are rejected by the ADR-012 guard (`scripts/adr/plan-id-scan.py`).
