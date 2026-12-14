---
id: 013
title: "Testing is mandatory"
status: amended
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-013.sh
---

# ADR-013: Testing is mandatory

## Rule

Even when a task doesn't strictly mention testing, write solid test cases
for all happy flows and edge cases with proper titles -- unless there's a
strong reason tests aren't needed, in which case request permission to
drop them and only do so once approved.

### Test file layout (FRONTEND/REACT)

- Co-located tests live in `__tests__/` subdirectories next to the code
  they exercise (e.g. `src/hooks/__tests__/use-scan.test.ts`).
- Shared test infrastructure (factories, mocks, routing helpers) lives in
  `src/test/` — never duplicate `FakeEventSource`, entity factories, or
  client-mock shapes across test files.

### Test data factories (BACKEND/RUST)

- Every domain entity has a canonical `seed_*` factory in
  `crates/core/src/test_support.rs` (gated behind the `test-utils`
  feature). Tests construct entities through factories, not by spelling
  out `NewLibrary { ... }` / `NewMediaItem::builder()...` struct literals
  inline.
- When a `New*` struct gains a required field, only the factory function
  changes — no test call site needs updating.
- Factories provide sensible defaults for every non-essential field;
  tests that need a specific value pass it as a parameter.

**Amendment (2026-10-04):** the canonical `seed_*` factories live in
`crates/db/src/test_support/` (`mariner-db`); `mariner-core` re-exports them
through its `test-utils` facade (ADR-018/ADR-073).

**Amendment (2026-12-14):** Vitest 4's AST-aware V8 coverage remapping
lowered the reported web coverage from lines 89.63, branches 84.71,
functions 78.81 to lines 83.96, statements 81.38, branches 75.09, functions
76.25 with no tests removed. The web floors in `web/vite.config.ts` and
`scripts/adr/guards/adr-013.sh` were recalibrated to 82 / 80 / 73 / 75; the
Rust floors are unchanged.

## Enforcement

- `scripts/adr/guards/adr-013.sh` — enforces this decision.
