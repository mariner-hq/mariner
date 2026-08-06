# 09 — Activity Feed & Presence

Real-time events from the server: scans, metadata updates, playback.
Backend shipped (MAR-048: SSE `/events`, persisted `/activity-feed`,
webhooks). The presence/now-playing strip is planned (MAR-058).

---

**P9.1 — Activity feed page**
**Prompt:** A timeline page: a vertical list of activity entries, each with
an icon in a small circle (library scan, poster refresh, playback started),
a plain-language line ("Library “Movies” scanned — 142 files found"), and a
relative timestamp ("5 min ago"). New entries slide in at the top live,
with a subtle "3 new events" pill that dismisses. The page is calm and
log-like but friendly.
**Covers:** shipped (persisted feed + SSE); desktop; variant — mobile
single column; an empty state ("No activity yet — scans and playback will
appear here").
**Key elements:** live updates arrive via the event stream without page
refresh; entries are grouped by moment, not one-per-second noise; clicking
a playback entry opens the title; retention is bounded (30 days) — the UI
never pretends history is infinite.

**P9.2 — Presence strip (planned, MAR-058)**
**Prompt:** A slim strip above the home rows: a row of small profile
avatars, each with a status dot and a caption under the strip — "Mom is
watching Example Title · Living room TV" — with the active title in the accent
color. A "who's watching" tooltip on each avatar shows the device name.
**Covers:** planned, opt-in feature; desktop; variant — the same strip
collapsed to a single "2 people watching" chip on mobile.
**Key elements:** presence is opt-in per profile (a "share my activity"
toggle in profile settings); clicking a watcher's entry offers "Join" when
party mode exists (P17.1) or just opens the title; never shows guests.

**P9.3 — Activity bell dropdown**
**Prompt:** The top-bar bell opened: a small dropdown with the four most
recent events (icon + line + time), a "Mark all read" quiet action, and a
"View all" link to the feed page (P9.1). An unread dot on the bell clears
when the dropdown opens. The dropdown maxes out at a handful of entries —
no scrolling inside it.
**Covers:** shipped; desktop; variant — mobile: bell opens a full-screen
activity sheet.
**Key elements:** the dropdown is a preview, not the feed; unread state is
per-profile; clicking an entry navigates to its subject.
