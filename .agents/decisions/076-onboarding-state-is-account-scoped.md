---
id: 076
title: "Onboarding state is account-scoped and the tour is self-contained"
area: frontend
date: 2026-10-04
status: accepted
enforced_by:
  - crates/core/src/profile/preferences.rs
---

# ADR-076: Onboarding state is account-scoped and the tour is self-contained

## Rule

MAR-097 reworked the first-run tour. It was a centered modal gated on a
`localStorage` flag — "seen" was a property of the browser, not the account,
so it reappeared on every new device and could never be replayed
deliberately. The tour now reads and writes account state.

An intermediate revision anchored the tour to live UI via `data-tour`
attributes and a positioning library. That proved fragile in practice: the
anchor frequently resolved to the app's largest region, the walkthrough stalled
on one section, and the tour could not run without content. The tour is now a
**self-contained walkthrough of mock UI**.

### Rules

1. **Tour completion is a hidden profile preference.** The key
   `onboarding.tour_completed` (Bool, default off) lives in the profile
   preference registry. Profiles are 1:1 with accounts (ADR-072), so the flag
   is per account and syncs across devices through the existing
   `/api/v1/me/preferences` surface. No device/local storage state.
2. **The preference registry has a `hidden` dimension.** A hidden preference
   is stored, validated, and transported (the client reads its value), but
   the settings UI must never render it as a control — it carries product
   state, not viewer-facing tuning. `ProfilePage` filters hidden keys out of
   its sections; the DTO exposes `hidden` so the client can too.
3. **The tour is self-contained.** It renders its own mock-UI illustrations
   rather than anchoring to live DOM. There is no `data-tour` registry and no
   positioning dependency. This removes coupling to the app's layout, avoids
   the "stuck on the biggest element" failure, and keeps the tour stable as
   screens change.
4. **There is no content gate.** The tour runs once the account has not
   completed it and preferences have loaded — never gated on the library
   having content, so it also runs on an empty library.
5. **Replay from the profile.** A "Replay product tour" control resets the
   flag and returns home, where the tour runs.
6. **It is a modal for accessibility (ADR-049).** It reuses the shared
   `Dialog` primitive for the focus trap, Escape-to-dismiss, and scrim; arrow
   keys move between steps, the step counter is announced, and each control is
   labelled.

### Deferred

- **Per-surface deep tours** (player, admin) — content and trigger model are
  out of scope here.
- **Tour analytics** — no completion/abandonment telemetry; the flag is
  single-bit state.

## Enforcement

- `crates/core/src/profile/preferences.rs` — the tests that prove this decision.
