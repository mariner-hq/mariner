# Mariner threat model

> Living document. Review it at every auth, streaming, guest-share, provider, theme-package or
> plugin-seam change. The production-excellence plan's security items (S1–S11) and the external
> auth/streaming reviews are the current assurance inputs.

## Purpose and scope

Mariner is a self-hosted media server. The operator runs one instance for a household or a small
group, usually behind a reverse proxy, with media on a NAS and one or more admin accounts. The
threat model covers the server, the web SPA, the container image, the bundled ffmpeg/ffprobe
artifact, and the data/cache directories.

Out of scope: the host OS and container runtime, the reverse proxy's own configuration, third-party
media players/clients, and the upstream metadata/subtitle services (we model their responses as
untrusted input).

## Assets

| Asset | Why it matters |
|---|---|
| Media files | Private library content; integrity and confidentiality. |
| Metadata/artwork/subtitles | Derived data; poisoned data can mislead users or inject markup. |
| Accounts, sessions, devices | Access to the library and admin actions. |
| Guest share tokens/URLs | Bearer access to specific content; leakage is a direct data exposure. |
| Parental ceilings/profiles | Safety boundaries for household members. |
| SQLite DB | Accounts, grants, playback state, jobs, overrides. |
| Data/cache dirs | HLS segments, downloads, subtitle cache, images; disk exhaustion. |
| Config/secrets | Provider keys, OIDC secrets, SMTP/webhook credentials. |
| ffmpeg/ffprobe children | Parse untrusted media; a compromised child is a host-level risk. |
| Admin surface | Can mutate libraries, users, jobs, settings, metadata. |

## Trust boundaries

| Boundary | Untrusted side | Controls |
|---|---|---|
| Browser ↔ API | Web SPA, cookies, headers, bodies | Session cookie (`HttpOnly`, `Secure`, `SameSite=Lax`), CSRF posture, CSP, auth rate limits, bounded bodies, output encoding. |
| LAN client ↔ API | Direct-play/HLS clients, Jellyfin-compat clients (future) | Same authn/authz; grants + parental ceiling on every content route; range/streaming bounds. |
| Guest token ↔ API | Anyone holding a share URL | Scoped, expiring, revocable token; token-bound HLS; no account/playback mutation; revocation checked at serve time. |
| API ↔ metadata/subtitle providers | Provider responses, redirects, images, archives | One SSRF boundary (`net_safety`), untrusted HTTP client (no proxy, no redirects), size caps, content-type checks, timeouts. |
| API ↔ NAS/filesystem | Library files, sidecars, paths, symlinks | Root containment, canonicalisation, no writes under roots by default, mount-health circuit, scanner bounds. |
| API ↔ ffmpeg/ffprobe | Media bytes, subtitles, container metadata | Argv construction from validated fields, no shell, bounded children, stderr drain, SIGKILL/timeout, no library writes. |
| Admin ↔ API | Admin sessions, settings, uploads, theme packages | Admin gate, audited mutations, no secret read-back, schema validation, upload caps. |
| Server ↔ OIDC provider | Discovery document, tokens, claims | State/nonce checks, constant-time state compare, issuer/audience validation, no open redirect. |
| Container ↔ host | Mounted volumes, devices, network | Non-root user, read-only media, explicit writable dirs, no privileged mode, hardware devices opt-in. |

## Adversaries

1. **Unauthenticated network attacker** — scans the public endpoint, probes auth/rate limits,
   tries SSRF via image/webhook/provider URLs, slowloris, oversized bodies.
2. **Authenticated low-privilege user or guest** — tries to read over-ceiling or ungranted
   content, enumerate other users' activity, reuse/guess HLS segments, escalate via admin routes.
3. **Malicious or compromised upstream** — metadata provider returns hostile HTML/URLs/oversized
   bodies; subtitle archive is a zip bomb; image redirects to loopback/metadata.
4. **Malicious media file** — malformed container/codec/subtitle data that crashes or exploits
   ffmpeg/ffprobe; a playlist path that escapes the session dir.
5. **Compromised guest token** — replayed against other items, after revocation, or against
   admin/user surfaces.
6. **Admin mistake or malicious admin** — accidental library write, secret leakage in logs,
   destructive migration/setting, unsafe theme/plugin package.
7. **Local/host attacker** — out of scope for application controls, but the app must not make it
   easier (no secrets in world-readable files, no root, no world-writable caches).

## Controls (current and planned)

- **AuthN/AuthZ:** server-side session validation; grants + parental ceiling on every content
  route; missing/foreign/over-ceiling collapse to 404 (ADR-061/071/074/085). Guest scopes and
  revocation. Admin gate on admin mutations.
- **SSRF:** one validated boundary for outbound fetches; no proxy, no redirects, private/CGNAT/
  metadata/loopback blocked; resolve-then-connect TOCTOU closed (S1/L1).
- **Input bounds:** browse filter depth/children, image/subtitle/theme body caps, upload caps,
  search query cap, bounded request bodies, timeouts (S4/S6/S11/R8).
- **Streaming:** per-user/global session caps, pause/teardown watchdogs, per-request grant
  rechecks, last-reader cancellation, segment completeness, source-loss detection (R3).
- **Filesystem:** library roots read-only by default; any export opt-in and root-contained;
  symlink/traversal tests; `:ro` integration/chaos runs (S10, ADR-105).
- **Processes:** no shell; validated argv; child bounds; stderr drained; SIGTERM drain and
  crash reconciliation (R1/R2/R4).
- **Data:** parameterized SQL; compile-time-checked static SQL (A4); migrations reviewed;
  backup/restore drill (R6).
- **Secrets:** write-only settings, masked responses, log redaction test (S9).
- **Web:** CSP with nonce/hash where feasible; no `unsafe-inline` widening; CSRF posture
  documented; no raw HTML injection from metadata.
- **Supply chain/release:** cargo-deny/audit, SBOM, signing, container CVE scan, secret/SAST
  scans (Phase 7).
- **Observability:** metrics/health/admin diagnostics without secrets; audit log for admin
  actions (O1/O3/O5).

## Assumptions

- TLS terminates at a reverse proxy the operator controls; `docs/remote-access.md` documents it.
- The host, container runtime and reverse proxy are trusted; we do not defend against root.
- Upstream providers are untrusted; their responses are data, never code.
- The operator grants library access deliberately; the default is deny.
- A guest URL is a bearer secret; leaking it is equivalent to leaking the shared content.

## Review triggers

Review this file when changing: auth/session/OIDC/device/guest-share code, HLS/remux/transcode
or download child-process handling, provider fetching or URL construction, theme/plugin package
validation, admin mutation routes, filesystem writes, or the container image's privileges/mounts.

## Open risks tracked by the program

S4 browse-filter DoS, S6 image body cap, N2 season-artwork rating, N3 enrichment grant, L1
webhook IP/TOCTOU, L3 OIDC state compare, R9 hung-mount health, R8 inbound abuse limits, and the
theming package parser (S9/T1/T2). S5 (SSE activity leak) is closed by the viewer-scoped stream
and server-side `EventAudience` filtering (ADR-106). See the production-excellence plan for owners
and acceptance tests.

## Out of scope

Root/host compromise, physical access, side-channel attacks on the host, third-party client
vulnerabilities, and denial-of-service that requires unlimited upstream bandwidth against the
operator's network.
