---
id: premise
title: "Mariner is a WIP — unpublished, quality and architecture above all"
status: accepted
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/premise.sh
---

# ADR-premise: Mariner is a WIP — unpublished, quality and architecture above all

## Rule

Governing premise — read before every other ADR. Mariner is **not a live
product**: never published anywhere, no users, not deployed, not in ALPHA or
RC. The repo's only consumers are the people writing it and the code itself.

Consequences — rights, not risks:

- **No existing data is sacred.** No production database to migrate, no
  legacy state to backfill, no pre-existing probe/progress/analysis to
  preserve. When a design needs to migrate data that predates the feature,
  the right answer is usually to drop the migration and break the old state.
- **Breaking changes are welcome.** API shapes, DTOs, config keys, schema —
  nothing is frozen. The only cost of a break is the code it touches.
- **Every line of code is judged on code quality and architecture above
  all.** The "we can't, it would break prod" hedge does not exist in this
  repo. When a clean architecture and a compatibility hack disagree, the
  clean architecture wins — always. The repo is the artifact; there is no
  deployed system to protect from it.
- **Legacy-data migrations are a smell, not a virtue.** Canonical example:
  the pre-MAR-045 chapters backfill existed only to re-probe already-probed
  items so their rows would contain a newly added field. Under this premise
  it should simply be deleted — old probe state has no value; a fresh probe
  is the natural shape.

This premise does not waive product decisions or the "never a guess" UX bar
(design P7.7). WIP is not permission to cut corners — it is permission to
**do the right thing without a production excuse**.

## Enforcement

- `scripts/adr/guards/premise.sh` — asserts the WIP posture is stated and that
  the decision remains registered.
