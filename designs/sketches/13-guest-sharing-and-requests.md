# 13 — Guest Sharing & Requests

Share tokens (shipped, MAR-036) and the guest-facing landing experience —
token creation, the guest page, plus the planned request inbox (MAR-079),
one-tap server invites (MAR-093), and "add via URL/barcode" (MAR-063).

---

**P13.1 — Share token creation**
**Prompt:** A modal "Share with a guest": a scope picker with two clear
choices — "Share a library" (dropdown of libraries with item counts) or
"Share one title" (search field for a specific item) — then an expiry
picker (24 hours / 7 days / 30 days / Never). A "Create link" button
generates the share URL, shown afterward in a read-only field with a
"Copy" button and a QR icon (planned pairing aesthetics, P17.3).
**Covers:** shipped (token issuance); desktop; variant — the created-link
confirmation state with the URL + "open preview" link.
**Key elements:** one token = one scope (library OR item) — the UI never
offers multi-select; expiry has a minimum (≥60s per backend); the copy
explains guests don't need accounts.

**P13.2 — Share tokens list**
**Prompt:** An admin list of issued share links: each row the shared
target ("Library: Movies" or "Title: Dune (2010)"), a status pill (Active /
Expired / Revoked), the expiry date, copy-link and revoke actions, and a
small "copied" confirmation. A header line shows the count of outstanding
links. Revoked rows remain visible but muted (the oversight view).
**Covers:** shipped (list incl. revoked/expired); desktop; variant —
mobile rows.
**Key elements:** revoke is one click and immediate (independent of
expiry); the list distinguishes "expired" from "revoked" visually and in
copy; guests' playback is never tracked here (no per-guest stats).

**P13.3 — Guest landing page**
**Prompt:** A minimal, branded page reached from a share link: centered
Mariner wave mark, a warm greeting — "You've been invited to watch
[Library: Movies / this title]" — and a single primary button "Browse" or
"Watch now". A quiet footer line: "Powered by Mariner · Self-hosted,
always free". The page is a destination, not an app — no nav, no login.
**Covers:** shipped backend (scope resolution), UI planned (deferred with
MAR-074 follow-ups); desktop + mobile; variants — expired state: "This
invitation has expired — ask the owner for a new link"; revoked state:
"This invitation was cancelled by its owner"; both calm, distinct, with a
wave motif.
**Key elements:** the two failure states must read differently (the API
distinguishes them); no sign-up ever; the page never reveals content
outside the token's scope.

**P13.4 — Guest browse & play**
**Prompt:** The guest experience inside the shared scope: a bare-bones
grid of the shared library's posters with the library name as the header,
no rail, no search, no profile — only a "Back to invitation" quiet link.
Tapping a poster opens a simple detail view (poster, title, overview,
Play button) and a minimal player. Everything visually echoes the main
app but stripped to essentials.
**Covers:** shipped (guest browse/stream endpoints); desktop + mobile;
variant — single-item scope: no grid at all, straight to the detail page.
**Key elements:** guests see exactly the token's scope and nothing else;
no favorites/collections/history for guests; the player has the same
controls but no resume state (no guest sessions).

**P13.5 — "Request something" inbox (planned, MAR-079)**
**Prompt:** A two-sided feature: for non-admins, a small "Request
something" button in the rail that opens a simple form — title, optional
note, optional URL — with a "sent" confirmation ("Your request is with
the server owner"); for admins, an inbox list of requests with accept
(opens re-match/search to add it) and dismiss actions, plus a status
per request (New / Done / Declined).
**Covers:** planned; desktop; variant — a badge count on the admin rail
item.
**Key elements:** requests are plain text + optional link — no complex
catalog matching in the form; the admin's accept path leads to the
existing re-match flow (P5.6); the requester can see status ("Still
waiting" / "Added!").

**P13.6 — One-button server invite (planned, MAR-093)**
**Prompt:** A "Share my server" dialog: one primary button "Create invite
link", then a result card with the link, expiry, and scope note ("Anyone
with this link can watch [scope]"). A second row offers "Generate QR"
for showing on a phone screen. The whole flow is a single dialog — no
wizard.
**Covers:** planned; desktop + mobile; variant — QR display state with a
"Done" acknowledgment.
**Key elements:** the link is a guest share token under the hood — same
revocation, same expiry; the dialog never asks for contact details or
emails; copy is scannable in 5 seconds.

**P13.7 — Add via URL / barcode (planned, MAR-063)**
**Prompt:** Inside the request form (P13.5), an "Add by URL" tab: a
single URL field with a "Fetch details" button that previews the title's
poster + name before sending the request; and an "Add by barcode" tab
with a scan-frame camera view for a barcode/QR on a disc or back cover,
showing a scanned-code confirmation line.
**Covers:** planned; mobile-first; variant — desktop shows a manual
code-entry field instead of a camera.
**Key elements:** scanning never fabricates a match — the preview comes
from a real lookup; the request is sent to the owner for approval, not
added directly (unless the requester is admin); the flow is camera-first
on mobile, input-first on desktop.
