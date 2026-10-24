---
id: 012
title: "Documentation"
status: amended
area: docs
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-012.sh
---

# ADR-012: Documentation

## Rule

- Keep in-code comments short; explain intent, constraints, or tradeoffs,
  never restate the code. Delete a comment that says what the line says.
- Do not cite `MAR-XXX` / `ADR-XXX` / issue numbers in code comments. The one
  exception: a link that explains *why* code exists (ADR-012 amendment
  2026-08-16). The rule bans duplicating documentation, not citing it.
- Name other brands/tools in `.md` docs, not in code comments.
- Every doc lives in `docs/`, is linked from `docs/README.md`, and has a
  bounded job:

| Doc | Job |
|---|---|
| `docs/architecture.md` | Stable shape only: crates, ERD, flows, config, errors, repos |
| `docs/api-getting-started.md` | Client-facing API guide |
| `docs/deployment.md` | Docker + single-binary paths, ffmpeg decision |
| `docs/remote-access.md` | TLS, proxies, tunnels, `trusted_proxies` |
| `docs/benchmarks.md` | Measured performance (ADR-009) |
| `docs/metadata-provider.md` | Verified provider research |
| `docs/features/<name>.md` | Feature deep-dives beyond the OpenAPI spec |
| `docs/plans/` | Active plans; shipped plans move to `archive/` |

- Keep `docs/architecture.md` in sync with the area a change touches:
  schema → §3, scanner → §7, providers → §6, errors → §9, crates → §2,
  config → §8, flows → §4/§5, gaps → §11, repositories → §10.
- Never append feature-history sections to `docs/architecture.md`. A feature
  that needs prose gets `docs/features/<name>.md`; the architecture doc gets
  at most a schema entry and a one-line pointer.
- API surface is documented by utoipa annotations → `/api/v1/openapi.json` and
  the getting-started guide. Do not duplicate endpoints in markdown.
- Task history belongs in `.agents/context.md`, not in reader docs.

## Enforcement

- `scripts/adr/guards/adr-012.sh` — comment citations + docs-index reachability.
- `python3 scripts/adr/check-docs-index.py` — every doc is linked from the index.

## Amendments

- 2026-08-16 — citing an ADR/task is allowed when it explains *why*.
- 2026-10-03 — the ADR series became one file per decision.
