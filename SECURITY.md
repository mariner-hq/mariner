# Security policy

Mariner 0.1.0 was released on 2026-12-03; the source remains private until v1. This policy
defines the process for the released 0.1.x line; builds from `main` between releases are
development snapshots.

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x (released 2026-12-03) | Yes — latest patch |
| Development snapshots (`main`, unreleased tags) | No formal support; fixes land on `main` |

Only the latest 0.1.x release receives security fixes. Older tags are not patched.

## Reporting a vulnerability

Please use **GitHub private vulnerability reporting** on
`github.com/mariner-hq/mariner` (Security → Advisories → Report a vulnerability). Do **not** open
a public issue, discussion or pull request for a suspected vulnerability.

Include:

- the affected version/commit and deployment shape (Docker image, bare binary, reverse proxy);
- a minimal reproduction or proof of concept;
- the impacted boundary (web session, LAN client, guest share, metadata/subtitle provider, NAS
  filesystem, admin surface, container/host);
- observed impact and any logs, with secrets redacted.

## Response

- **Acknowledge:** within 7 days.
- **Triage:** severity and affected versions within 14 days.
- **Fix/disclosure:** coordinated with the reporter; target 90 days, sooner for critical issues.
  We will credit reporters who want credit.
- **Advisory:** published with affected versions, fixed versions, and mitigations.

This is a self-hosted project without a bug bounty. Good-faith research that follows this policy
is welcome; we will not pursue legal action for accidental impact that stays within the reporter's
own deployment and follows responsible-disclosure norms.

## Scope

In scope:

- the Mariner server (`crates/`), the web SPA (`web/`), the container image and its runtime
  dependencies, the bundled ffmpeg/ffprobe artifact, and the shipped configuration defaults;
- authentication, authorization, parental controls, guest shares, HLS/remux/transcode, scanning,
  metadata/subtitle providers, downloads, and the admin surface.

Out of scope:

- third-party clients, media players, metadata/subtitle providers, reverse proxies and host
  configuration (report those upstream);
- issues that require a compromised host, root, or physical access;
- missing hardening headers with no demonstrated impact, and automated-scanner output without a
  reproduction.

## Security-relevant defaults

- Library roots are read-only by default; Mariner must not write inside them.
- Outbound fetches are validated at one boundary (no loopback/LAN/CGNAT/metadata endpoints).
- Auth failures, foreign resources, and over-ceiling content collapse to the same 404.
- Secrets are write-only and masked in admin responses and logs.

See `docs/security/threat-model.md` and the production-excellence plan for the current control set.
