# Plugin/extension seam — research report

> **Status:** research/report only. This document is an input to the separate plugin SDK effort.
> **No plugin implementation ships in 0.1.0.** ADR-100 is deliberately left free for that effort.
> The production-excellence program (A7/C2) only studies, plans and reports; it does not add
> traits, registration, loading, sandboxing or any real extension.

## 1. What exists today

Mariner already has several internal extension-shaped seams, but none is a public plugin API:

| Seam | Current shape | Notes |
|---|---|---|
| Metadata providers | `crates/providers` provider trait(s); TMDb/TVDb/MusicBrainz implementations | Additive today, but compiled in and wired at startup. |
| Filename parsing | `crates/naming` pure parser | No registration point; scanner calls it directly. |
| Subtitle providers | `crates/providers/src/subtitles` + `mariner-subtitles` conversion | OpenSubtitles/SubDL/Podnapisi are compiled-in. |
| Background work | `Job` catalog + `QueueService` (ADR-088) | A natural execution surface for out-of-tree jobs, but jobs are compiled-in. |
| Scheduled tasks | `ScheduledTask` registry + executor (ADR-079) | Same: compiled-in executors. |
| Events | `EventBus` topics/subscriptions | A plugin could consume events, but there is no subscriber registration boundary. |
| Playback decisions | `HlsService`/remux/probe planning and ffmpeg invocation (`crates/media`) | Transcode hooks are internal functions, not a contract. |
| Theming | Declarative JSON packages + `themes/contract.json` (ADR-089) | The closest existing "extension package" model: data-only, validated, versioned. |

The theming engine is the best local precedent for a *data-only* extension surface: a versioned
contract, validation, a registry, and no arbitrary code execution. Code plugins are a much larger
security and lifecycle problem.

## 2. Candidate extension points

Ranked by value and risk. The SDK effort should choose a deliberately small first set.

1. **Metadata provider** (highest value; already trait-shaped). Needs provider identity, config
   schema, rate limits, HTTP client policy, caching, error mapping, and a trust boundary for
   untrusted response bodies.
2. **Subtitle provider** (same shape as metadata; already several implementations).
3. **Notification sink** (low risk, high utility): receive domain events and deliver to
   webhook/Discord/email/etc. Needs event filtering, secret storage, retries, and SSRF policy.
4. **Scanner/naming extension** (high risk): arbitrary parsing of untrusted filenames; pure
   function, but a bad extension can mis-scan a library.
5. **Transcode/playback hook** (highest risk): influences ffmpeg argv and the serving plan;
   requires a capability model and process isolation.
6. **Auth/authorization extension** (do not expose in a first SDK): would sit on the security
   boundary and needs a much stronger review.

## 3. Runtime model options

| Model | Pros | Cons |
|---|---|---|
| **In-process, compiled-in** (current) | Fast, simple, no IPC | Every provider ships in the binary; cannot be third-party without rebuilding. |
| **In-process, dynamic library** | Fast; direct trait calls | ABI instability, unsafe loading, a crash takes the server down, no sandbox. Reject for a first SDK. |
| **Out-of-process sidecar (JSON-over-stdio/HTTP)** | Crash isolation, language-agnostic, resource limits, clear trust boundary | IPC/latency, packaging/supervision, more operational surface. **Recommended first target.** |
| **WASM sandbox** | Strong isolation, portable | Runtime dependency, limited host APIs, ecosystem/tooling cost. Consider later. |

Recommendation for the SDK effort: start with a **sidecar contract** for metadata/subtitle/
notification extensions; keep scanner/transcode hooks in-process and first-party until the
contract is proven. Do not ship a dynamic-library loader.

## 4. Contract and lifecycle

Minimum contract the SDK must define:

- **Manifest:** id, name, version, API version, capabilities, config schema (JSON Schema), entry
  command/URL, health endpoint, resource limits.
- **API versioning:** explicit `api_version`; the host refuses unknown majors; additive minors.
- **Lifecycle:** discover → validate → configure → start → health-check → serve → drain → stop.
  A failed start must not take down the server; a crashed extension is marked unhealthy.
- **Capabilities:** least privilege per capability (metadata read, HTTP egress allowlist, event
  subscribe, notification send). No ambient filesystem/network access.
- **Config/secrets:** the host owns secret storage; extensions receive only their scoped config.
- **Observability:** structured logs, health, metrics, and a per-extension error budget.
- **Upgrade/rollback:** version pinning, config migration, and an explicit "disable" path.

## 5. Security and trust boundaries

The SDK is a security boundary, not a convenience API. It must answer:

- **Code execution:** out-of-process by default; no `dlopen`; no arbitrary shell.
- **Network:** extensions get an explicit egress policy; metadata response bodies are untrusted
  (size caps, content-type checks, no redirect-to-private; reuse `net_safety`).
- **Filesystem:** no library-root writes; only an explicit, contained work directory.
- **Secrets:** host-injected, write-only, redacted from logs; no global config read.
- **Resource limits:** CPU/memory/time per call; bounded queues; crash-loop backoff.
- **Supply chain:** signed/verified extension artifacts, SBOM, dependency review.
- **Auth:** extensions never see session tokens or password hashes; event payloads are redacted
  per capability.

This is a superset of the existing threat model; the SDK effort should add its own threat-model
review before any third-party extension is enabled.

## 6. API shape and compatibility

- Keep the **native Mariner API canonical**; a plugin API is a separate contract.
- The host-side Rust traits should remain internal; the wire contract is the stable boundary.
- Version the contract independently of the HTTP API and the database schema.
- Publish a conformance test suite and a sample extension; an extension that cannot pass the
  suite is not supported.
- Plan for deprecation: a capability can be removed only after a major contract bump and a
  migration window.

## 7. Operational model

- Install: operator places a signed artifact/definition; the host validates the manifest.
- Enable/disable: explicit, persisted, audited.
- Health: per-extension status in the admin diagnostics + `/metrics`.
- Failure: the server continues; the extension is marked degraded/offline; requests that need it
  return an honest error (no silent fallback to a different provider unless configured).
- Upgrade: drain, replace, re-validate; rollback on failed health.
- Backup/restore: extension config is part of the DB/config backup; artifacts are not.

## 8. Recommendation and hand-off

1. **0.1.0 does not implement plugins.** This report is the input; no code, no ADR, no seam.
2. The separate SDK effort owns ADR-100 and the implementation. Start with the sidecar contract
   for metadata/subtitle/notification, plus a conformance suite and one sample extension.
3. Do not expose scanner/transcode/auth hooks until the sidecar model is proven.
4. Revisit WASM only if the sidecar model cannot meet latency/resource goals.

## 9. Open questions for the SDK effort

- Sidecar transport: stdio JSON-RPC vs local HTTP vs Unix socket; what is the latency budget?
- How does an extension declare egress allowlists without weakening SSRF guarantees?
- What is the minimum capability set for a metadata provider that still prevents library
  enumeration or private-network access?
- How are extension events filtered/redacted per capability?
- What is the support matrix (language runtimes, architectures, packaging)?
- How does the host enforce memory/CPU/time limits portably?
- What is the deprecation policy for a capability?

## 10. Scope statement

This document is **research only**. It does not add a plugin trait, a loader, a registry, a
sidecar supervisor, a manifest parser, or a sample extension. The production-excellence program
does not touch plugin implementation; the separate SDK effort does.
