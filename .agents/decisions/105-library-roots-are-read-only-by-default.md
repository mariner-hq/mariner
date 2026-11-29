---
id: 105
title: "Library roots are read-only by default"
status: accepted
area: backend
date: 2026-11-29
enforced_by:
  - scripts/adr/guards/adr-105.sh
---

# ADR-105: Library roots are read-only by default

## Rule

1. **Default is read-only.** With default config, no production path creates,
   writes, renames, deletes, or chmods anything under a configured library
   root. Scan, probe, and enrichment read the tree; their state lives in the
   database or in a server-owned cache directory resolved from config.
2. **Writes are opt-in.** Any future library write (the first candidate is NFO
   export, `mariner_providers::export`) ships behind an explicit, default-off
   config setting. A write path that runs without the opt-in is a defect.
3. **Canonicalize, then contain.** Before writing, a caller resolves the
   library root and the target with `std::fs::canonicalize` (following
   symlinks), and refuses the write unless the canonical target is a direct
   child of the canonical root and of the item's own directory. Same-directory
   only: no traversal from metadata, no path built from NFO content.
4. **Fail loud.** A rejected or failed write returns an error the caller
   surfaces; it is never silently skipped or retried against another path. A
   read-only/filesystem failure in a write path must not be swallowed.
5. **No accidental wiring.** `mariner_providers::export` is a public API with
   no production caller today. It stays unwired until rule 2 and rule 3 have
   tests, and the guard below is updated deliberately as part of that change.

## Enforcement

- `scripts/adr/guards/adr-105.sh` — fails if a filesystem mutator appears in
  the scanner or enrichment production modules, if the NFO export gains a
  production caller outside `mariner-providers`, if the regression test or the
  architecture note disappears.
- `crates/core/src/library_write_safety_tests.rs` — seeds a `0o555` library
  root, runs the default scan → probe → NFO enrichment pipeline, and asserts a
  full mtime/size/type/mode snapshot is unchanged. Non-root runs also prove
  the seal rejects a write.

## Consequences

- The operator can mount media `:ro` and treat "Mariner never writes into
  libraries" as a checked invariant, not a convention.
- Any NFO-export feature pays an up-front config gate, canonicalization, and
  containment test before it can ship — deliberately slower than a one-line
  `fs::write`.
- Tests that run as uid 0 cannot rely on `chmod` for enforcement; the snapshot
  comparison remains the authoritative check and the chmod assertion is
  skipped with a note.

## Amendments

- 2026-11-29 — initial decision; NFO export documented as unwired public API.
