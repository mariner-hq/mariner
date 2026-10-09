# ADR-076: Onboarding state is account-scoped and the tour is anchored
MAR-097 reworked the first-run tour. It was a centered modal gated on a
`localStorage` flag — "seen" was a property of the browser, not the account,
so it reappeared on every new device and could never be replayed
deliberately. The tour now reads and writes account state and points at the
real UI.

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
3. **The tour anchors to real UI through a target registry.** Components opt
   in with a `data-tour="<id>"` attribute; the tour resolves the visible
   element itself. It never reaches into another component's internals or
   drills refs through the shell. A target rendered more than once (the
   desktop rail and the mobile bottom nav) resolves to the visible copy.
4. **Positioning uses `@floating-ui/react`.** The callout is a fixed-strategy
   portal positioned with `offset`/`flip`/`shift` and `autoUpdate`. ADR-062
   justification: collision avoidance and tracking across scroll/resize/
   overflow are exactly what this library exists for; a hand-rolled version
   would duplicate battle-tested behavior for no benefit.
5. **The tour is scoped to the home surface.** It opens only once home has
   content and the account has not completed it, so it never overlays an
   empty or loading app. A "Replay product tour" control on the profile page
   resets the flag and returns home, where the tour runs.
6. **It is a modal for accessibility (ADR-049).** Focus is trapped, Escape
   dismisses, arrow keys move between steps, the step counter is announced,
   and motion respects `prefers-reduced-motion`. When a target is hidden on
   the current viewport the callout falls back to a centered card.

### Deferred

- **Per-surface deep tours** (player, admin) — the target-registry engine
  supports them, but the content and trigger model are out of scope here.
- **Tour analytics** — no completion/abandonment telemetry; the flag is
  single-bit state.
