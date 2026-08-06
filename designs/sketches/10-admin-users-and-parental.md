# 10 — Admin — Users & Parental Controls

Account management, per-user library access, parental rating limits and
PIN. Backend shipped (MAR-032/033/034). Screen-time limits (MAR-066) and
watch-time stats (MAR-069) are planned.

---

**P10.1 — Users list**
**Prompt:** An admin table of household accounts: each row an avatar,
display name, username, a role badge (Admin / User), a content-rating
limit chip ("PG-13"), a small count of granted libraries, and a row menu
(Edit, Reset password, Delete). A primary "Add user" button top-right.
Rows are calm, scannable, with ample padding.
**Covers:** shipped (users endpoints); desktop; variant — mobile cards
instead of a table.
**Key elements:** the admin's own row is marked "You"; delete has a
confirm dialog (and warns it removes the account's favorites/playback);
role and rating chips are visible without opening the row.

**P10.2 — Create / edit user form**
**Prompt:** A modal or page with a two-column form: left — display name,
username, password (with strength hint) or "invite by link" alternative,
role radio (Admin / Standard user); right — a parental section: a content
rating selector as a labeled slider or chip row (G → PG → PG-13 → R →
NC-17, "No limit" at the top) and a PIN field (4–8 digits, optional) with a
note "PIN lets this user temporarily lift their own limit for a session".
Save / Cancel bar at the bottom.
**Covers:** shipped; desktop; variants — edit mode (password left blank to
keep), PIN locked state showing "Temporarily locked after too many wrong
attempts".
**Key elements:** rating options match the real severity table (G/TV-Y…
NC-17) — never a free-text field; unknown ratings behave conservatively
(server-side), the UI just warns "Regional ratings may be treated as
restricted"; the PIN is optional and cleared with an "unset" action.

**P10.3 — User library access editor**
**Prompt:** A panel listing the server's libraries with a toggle per
library: on = "can browse and stream", off = "no access". A header line
explains "Users only see libraries you switch on — default is no access."
A per-library note shows item counts.
**Covers:** shipped (per-user library grants); desktop; variant — compact
checklist on mobile.
**Key elements:** default-deny is the model — toggles start off for new
users; changes save immediately or via one Save bar (pick one, keep
consistent); parental rating still applies on top of library access.

**P10.4 — Screen-time limits (planned, MAR-066)**
**Prompt:** A per-profile settings card: "Screen time" with a daily limit
selector (e.g. 1h / 2h / no limit) and a week grid of hours showing when
watching is allowed, editable by dragging or tapping blocks. A small status
line: "Kid's profile reaches its limit at 8:15 tonight." Soft, family
friendly.
**Covers:** planned feature; admin + parent profile, desktop; variant —
the "limit reached" screen the kid sees: a friendly "Time's up for today"
card with a lock motif and a "Request more time" button that pings the
parent profile.
**Key elements:** limits are separate from content ratings (both can apply);
the request-more-time flow is a first-class path, not an easter egg.

**P10.5 — Watch-time stats (planned, MAR-069)**
**Prompt:** A simple personal stats card on the profile menu or a small
page: "You watched 14 hours in July" with a gentle bar of the last 6 months
and a breakdown line ("8h movies · 6h shows"). Minimal, non-gamified —
informative, not a leaderboard.
**Covers:** planned feature; any profile (own stats only), desktop;
variant — admin view shows per-user summary chips.
**Key elements:** numbers come from real playback-state data; no streaks,
no badges — it's a mirror, not a score; privacy: stats are never shown to
other users.
