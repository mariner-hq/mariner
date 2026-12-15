---
id: premise
title: "Mariner is pre-1.0: quality, architecture and no breaking changes"
status: accepted
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/premise.sh
---

# ADR-premise: Mariner is pre-1.0: quality, architecture and no breaking changes

## Rule

Governing premise, read before every other ADR. Mariner is **pre-1.0**:
releases are public and in use, and the project has not reached v1 yet.

Consequences:

- **No breaking changes between releases.** Public API shapes, DTOs, config
  keys, database schema and release artifacts stay compatible. Add new
  fields, endpoints, parameters and migrations; keep existing ones working.
  Removing or changing the meaning of a public surface requires a new version
  prefix (for example `/api/v2`) or a major version, with a migration path
  for existing users.
- **Existing data and configs are preserved.** Databases and configuration
  files from an earlier release must migrate forward without data loss.
  Backfills are legitimate when a change needs them; the cost is carried by
  the project, not the user.
- **Every line of code is judged on code quality and architecture above
  all.** Compatibility is a requirement, not a hack: when a clean design and
  a compatibility constraint disagree, design an additive, versioned path
  instead of breaking users. The repo is the artifact and its public surface
  is a contract.
- **Pre-1.0 is not permission to cut corners.** It is the stage of the
  product, not a license to break the public surface or the "never a guess"
  UX bar (design P7.7).

## Enforcement

- `scripts/adr/guards/premise.sh`: asserts the pre-1.0 and no-breaking-changes
  posture is stated and that the decision remains registered.
