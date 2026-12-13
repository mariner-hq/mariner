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
- Engineering docs live in `docs/`, are linked from `docs/README.md`, and have
  a bounded job:

| Doc | Job |
|---|---|
| `docs/architecture.md` | Stable shape only: crates, ERD, flows, config, errors, repos |
| `docs/testing.md` | Test strategy, nextest/Miri/criterion, CI gates |
| `docs/benchmarks.md` | Measured performance (ADR-009) |
| `docs/chaos.md` | Failure-injection harness and scenario matrix |
| `docs/packaging.md` | Release process, SBOM, signing, multi-arch, ffmpeg decision |
| `docs/security/threat-model.md` | Assets, trust boundaries, adversaries, controls |
| `docs/plans/` | Gitignored local scratch: active plans, archives, research, QA |

- User-facing documentation lives in the separate `mariner-docs` repository:
  installation, configuration, remote access, feature guides, API overview,
  and roadmap. Do not add user guides to this repository.
- Local-only research and internal QA records live under `docs/plans/`, which
  is gitignored. Public docs must never link to it.
- Keep `docs/architecture.md` in sync with the area a change touches:
  schema → §3, scanner → §7, providers → §6, errors → §9, crates → §2,
  config → §8, flows → §4/§5, gaps → §11, repositories → §10.
- Never append feature-history sections to `docs/architecture.md`. A change
  that needs user-facing prose updates `mariner-docs`; the architecture doc
  gets at most a schema entry and a one-line pointer.
- API surface is documented by utoipa annotations → `/api/v1/openapi.json`.
  The client-facing walkthrough lives in `mariner-docs`. Do not duplicate
  endpoints in Markdown.
- Task history belongs in the project tracker, not in reader docs.
- No `MAR-XXX` tracker codes in `docs/` or `README.md`. ADR citations are
  allowed because `.agents/decisions/` ships with the repository.

## Enforcement

- `scripts/adr/guards/adr-012.sh` — comment citations, tracker-code bans in
  `docs/` and `README.md`, and docs-index reachability.
- `python3 scripts/adr/check-docs-index.py` — every engineering doc is linked
  from the index. `docs/plans/` is skipped because it is local-only.

## Amendments

- 2026-08-16 — citing an ADR/task is allowed when it explains *why*.
- 2026-10-03 — the ADR series became one file per decision.
- 2026-12-05 — user-facing docs moved to `mariner-docs`; this repository keeps
  engineering docs only. Research and QA records moved to gitignored
  `docs/plans/`.
- 2026-12-13 — the guard now rejects `MAR-XXX` codes in `docs/` and `README.md`.
