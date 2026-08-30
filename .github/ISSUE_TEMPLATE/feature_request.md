---
name: Feature request
about: Suggest a feature for Mariner
title: ''
labels: enhancement
assignees: ''
---

## Problem

<!-- What can't you do today? Describe the user story, not the implementation.
Mariner is a self-hosted media server -- who is this for, and what are they
trying to do? -->

## Proposed solution

<!-- How might Mariner address this? Sketches welcome. -->

## Design implications

<!-- Check the ones that apply -- these determine whether this needs an ADR
proposal (see CONTRIBUTING.md → "The design-decision (ADR) process") before
implementation can start: -->

- [ ] **Schema change** -- new table/column, needs a migration and an
      `docs/architecture.md` §3 ERD update
- [ ] **Config change** -- new field in `mariner.toml.example` (+ env var and
      `test_example_toml_structure` coverage per the config-field checklist)
- [ ] **API surface change** -- new endpoints/DTOs; additive-only within
      `/api/v1`, and new routes must be registered in the OpenAPI spec
- [ ] **New external dependency** -- license must be compatible with the dual
      MIT/Apache-2.0 posture (see the ffmpeg/GPL boundary in CONTRIBUTING.md)
- [ ] **New metadata provider** -- must implement the common provider trait
      (ADR-005), never special-cased into shared logic
- [ ] **Performance-sensitive** -- must be checked against the north-star
      numbers and recorded in `docs/benchmarks.md` (ADR-009)

## Related task

<!-- Does this map to a pending MAR-### in .agents/tasks/TASKS.md, or should
it be added to the queue? -->
