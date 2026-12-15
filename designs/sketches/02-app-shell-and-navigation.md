# 02: App Shell & Navigation

The persistent chrome around every page: top bar, left rail, profile
switching, and the simplified modes (kid, grandparent, mobile). The desktop
shell ships with MAR-074; profile quick-switch (MAR-091) and the simplified
modes (MAR-081, MAR-089) are planned.

---

**P2.1, Desktop app shell**
**Prompt:** A dark media-server app frame with a single top bar. Place the
Mariner mark, Home, Libraries, Music, Favorites and More before search.
Keep activity, watch rooms when available, and the account capsule on the
right. Rail themes retain the vertical navigation column.
**Covers:** standard user + admin (admin sees the extra group), desktop 16:9.
**Key elements:** rail collapses to icons on narrow widths; active section is
clearly highlighted; the bell carries an unread dot when the activity feed
has new items; avatar menu holds profile switch + sign out.

**P2.2, Profile menu / family quick-switch**
**Prompt:** The avatar menu open: a small popover listing the household
profiles as avatar rows, each with name, a subtle role hint, and one-tap
switch (no password, no PIN). At the bottom: "Manage profiles" and "Sign
out". One avatar shows a small "you" marker for the active profile.
**Covers:** MAR-091 planned feature; desktop; variant, the same picker as a
full-screen overlay on TV/mobile.
**Key elements:** switching is instant (profiles are PIN-free by default);
parental restrictions follow the profile, so switching visibly changes the
catalog; kid profiles can't open this menu into admin actions.

**P2.3, Kid-safe home shell**
**Prompt:** A brighter, simplified version of the app for a child profile:
fewer, larger, rounded navigation tiles (Home, Movies, Shows, Search) and
no admin sections. The palette is warmer and softer, deep blue softened,
friendly accents. Big poster cards with generous spacing.
**Covers:** MAR-081 planned; kid profile, desktop + tablet; variant, the
same shell with the parental PIN gate button in the top corner for
over-limit content.
**Key elements:** zero admin surfaces; search is scoped to the allowed
catalog; content rows are curated (only what the profile's rating limit
allows).

**P2.4, Grandparent mode shell**
**Prompt:** The app with a high-contrast, large-text treatment: much larger
typography, high-contrast text on dark backgrounds, thick visible focus
outlines, and simplified navigation, a single prominent "Watch" row and a
few big buttons instead of dense menus. Calm, legible, uncluttered.
**Covers:** MAR-089 planned; accessibility mode, desktop + tablet.
**Key elements:** toggle lives in the profile menu; no small tap targets;
keyboard/arrow navigation is first-class.

**P2.5, Mobile shell**
**Prompt:** The same app in a phone viewport: compact mark, search, activity
and account above; Home, Libraries, Music, Favorites and overflow below.
Keep the music transport above the safe area and the bottom navigation.
**Covers:** standard user, mobile portrait; variant, landscape with a
compact left rail.
**Key elements:** bottom nav mirrors the desktop rail; the player is one tap
from any row; the activity bell moves into the top bar's right side.
