# 12 — Admin — Settings, Webhooks & Devices

Server-level settings: webhooks (shipped, MAR-048), general settings,
downloads configuration (shipped, MAR-046), plus planned surfaces —
default track rules (MAR-071/053), device management (MAR-096), bandwidth
caps (MAR-073), energy scheduling (MAR-062), cross-server sync (MAR-047),
media health check (MAR-095).

---

**P12.1 — Webhooks manager**
**Prompt:** An admin list of webhook endpoints: each row a URL, an enabled
toggle, a summary of subscribed events ("scan.completed, item.metadata.
updated"), and a row menu (Test, Delete). A primary "Add webhook" button
opens a form: URL field, event checkboxes grouped by category (Scans,
Metadata, Playback), an enabled toggle, and a "Send test event" button
with a last-delivery status line ("Delivered 2 min ago" / "Failed — will
retry").
**Covers:** shipped (webhook CRUD + delivery); desktop; variant — empty
state with a one-line explainer ("Webhooks let other apps react to your
server's activity").
**Key elements:** event names shown in plain language with technical names
in parentheses; the enabled toggle is instant; the test button actually
delivers a sample event; failures show the bounded-retry reality in plain
words.

**P12.2 — General server settings**
**Prompt:** A settings page grouped into cards: "Server" (name, default
language, timezone), "Session" (session length selector: 24h / 7 days /
30 days, with an "end all sessions" danger action), "Sign-in" (OIDC status
card: configured provider + issuer, or "Not configured" with a link to
docs), and "Logging" (level dropdown, format toggle text/JSON). Calm
grouped layout, save-per-card.
**Covers:** mixed — config fields exist (session expiry, logging); the
settings UI is new; desktop; variant — mobile stacked cards.
**Key elements:** every control maps to a real config field (mariner.toml
/ env) — the UI edits the same values, never invents new ones; "end all
sessions" has a confirm; OIDC changes note that a restart may be needed.

**P12.3 — Downloads settings**
**Prompt:** A settings card for offline downloads: cache location (path
field with default shown), a "delete downloads after" duration selector
(24h / 7 days / never), current cache usage ("3.2 GB of downloads cached"),
and a "Clear downloads" action with confirm.
**Covers:** shipped config (cache dir + TTL); desktop.
**Key elements:** the TTL options match the configurable expiry; clearing
shows a count before confirming; storage numbers are real from the cache
directory.

**P12.4 — Media health check (planned, MAR-095)**
**Prompt:** An admin report page: a summary header ("3 files need
attention") and a list of flagged files — each row a thumbnail, title,
the issue in plain language ("File can't be read", "Video track missing",
"Metadata not found"), a path line, and actions (Retry, Remove from
library). A "Run check" button re-runs the scan-based validation.
**Covers:** planned; desktop; variant — healthy state ("All files look
good" with a check motif).
**Key elements:** issues map to real probe/scan outcomes; "Remove from
library" is the soft-delete (missing_since) — never file deletion; the
list paginates like every other list.

**P12.5 — Client device management (planned, MAR-096)**
**Prompt:** A page listing active sessions/devices per profile: each row a
device icon, name (browser, OS), last-active time, and a "Sign out" /
"Revoke" action. A header explains "Devices signed in to your server".
**Covers:** planned (sessions table exists); desktop; variant — the user's
own device list (self-service) vs admin's full list.
**Key elements:** revoking kills the session server-side immediately;
current device is marked "This device"; per-user filtering for admins.

**P12.6 — Bandwidth cap (planned, MAR-073)**
**Prompt:** A settings card: "Remote streaming limit" with a dropdown
(No limit / 2 Mbps / 5 Mbps / 10 Mbps / Custom) and a one-line explainer
"Limits streams to friends and remote viewers — home playback is never
capped." A custom value reveals a number field.
**Covers:** planned; admin; desktop.
**Key elements:** the cap is remote-only by design (home LAN excluded) —
the UI says so explicitly; the option list matches real transcode
bitrates (HLS ladder tiers).

**P12.7 — Idle / energy scheduling (planned, MAR-062)**
**Prompt:** A "Power" settings card: a toggle "Shut down server when idle",
an idle-time selector (30 min / 1h / 2h), and a note that it triggers only
when nothing is playing and no one is connected. A "Wake on schedule" row
with optional daily boot time.
**Covers:** planned; admin; desktop.
**Key elements:** the guardrails are explicit (never shuts down mid-play);
this only applies to self-managed hardware — the card is hidden on
containerized setups, so don't design it as always-visible.

**P12.8 — Cross-server watch-state sync (planned, MAR-047)**
**Prompt:** A "Sync" settings card: a pairing field for a second Mariner
server (URL + a pairing token), a "Pair" button, a status line ("Paired
with home-server — last sync 3h ago"), and a toggle "Sync watch state and
favorites" with a last-sync time. A "Sync now" button.
**Covers:** planned; admin; desktop; variant — pairing token entry screen
(a code-style input) when initiated from the other server.
**Key elements:** sync is watch-state only (positions + favorites) — the
copy says so ("Files and metadata are never synced"); pairing uses
revocable tokens (guest-token model); a "Remove pairing" action exists.

**P12.9 — Default subtitle / audio rules (planned, MAR-071/053)**
**Prompt:** A per-profile settings card: "Default audio" (language picker +
"prefer original"), "Default subtitles" (Off / pick a language / "Always
on"), and a memory toggle "Remember my choices per show". Each profile
sees its own card; a small preview line shows the resolved rule ("English
audio, no subtitles").
**Covers:** planned; desktop; variant — per-profile subtitle memory chip
shown in the player's subtitle menu (P7.4).
**Key elements:** choices apply server-side at playback start; the memory
toggle is per-profile; language lists are the real track languages found
in the library.
