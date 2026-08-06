# 15 — Onboarding & Meta Pages

First-run and standalone pages: the setup wizard (MAR-077, MAR-092,
MAR-091 tie-ins), the guided tour (MAR-097), plus the donation/support
page (MAR-041) and the roadmap/changelog page (MAR-098). All planned
except the donation stance, which is a real product decision (ADR-008).

---

**P15.1 — Setup wizard — welcome**
**Prompt:** A calm, dark full-screen wizard opening on a fresh server: a
large wave/compass mark, the server name, a warm headline ("Let's set up
your Mariner"), one line of plain copy ("Point it at your media folders
and it will do the rest"), and a step indicator (1 of 4) with a "Get
started" button. No clutter — the ocean-vibe backdrop, one action.
**Covers:** planned (MAR-077); first-run admin; desktop + mobile.
**Key elements:** the wizard is skippable to the app at any step (a quiet
"skip for now" link); it only appears on a truly fresh install; each step
is one decision, no walls of fields.

**P15.2 — Setup wizard — add library folders**
**Prompt:** Wizard step 2: "Add your media folders". A list of detected
folders with sizes (real filesystem detection) each with an add toggle,
plus a manual "Add a folder" path field with a browse affordance. Each
added folder gets a type suggestion ("Looks like TV shows") that the user
can change. Selected folders show in a summary strip with a "Scan
everything" button.
**Covers:** planned (MAR-077); desktop; variant — mobile with file-browser
sheet instead of drag-drop.
**Key elements:** detection is real (scans common media dirs); type
mapping is suggested but always editable; nothing is scanned until the
user advances — no surprise long waits.

**P15.3 — Setup wizard — first scan progress**
**Prompt:** Wizard step 3: the guided scan (reuses P11.3's language and
visuals but framed as a wizard step): a large progress ring, changing
plain-language stage lines ("Finding files…", "Fetching posters…",
"Reading details…"), a live item counter, and a reassuring note "You can
browse as soon as the first titles are ready." A "Continue" button
appears when the scan completes with a summary ("142 movies added").
**Covers:** planned (MAR-092); first-run admin; desktop + mobile.
**Key elements:** stages map to real pipeline phases; the "browse early"
note is honest (streaming works incrementally); failures appear as a
quiet "4 files couldn't be read" line with details behind a link.

**P15.4 — Setup wizard — invite family / profiles**
**Prompt:** Wizard step 4: "Who watches here?" — a row of empty profile
slots (avatar circles with a "+"), an "invite by link" card for family,
and a finished state showing the created profiles with a "Go to home"
primary button. Each slot's add flow is the create-user form (P10.2)
slimmed to display name + avatar + optional kid-mode toggle.
**Covers:** planned (ties to MAR-091); first-run admin; desktop + mobile.
**Key elements:** this step is skippable (admins can add users later);
the kid-mode toggle pre-configures parental limits; invites use real
user accounts, not placeholders.

**P15.5 — First-run guided tour (planned, MAR-097)**
**Prompt:** The app after setup with a lightweight onboarding overlay:
three or four tooltip-style callouts pointing at real UI — "Search
everything", "Your continue-watching row", "The bell shows what's
happening on your server", "Admin lives here" — each with a "Next" /
"Skip tour" control and a progress dots indicator. Calm, precise,
dismissible at any point.
**Covers:** planned; standard user + admin; desktop; variant — a
"Welcome back — what's new" variant for upgraded servers.
**Key elements:** callouts point at real elements (they only render when
those elements exist); the tour never re-appears once dismissed;
progress dots show position, no long text.

**P15.6 — Donation / support page (planned, MAR-041)**
**Prompt:** A standalone page, reachable from the profile menu or
settings: a warm, minimal page — the wave mark, "Mariner is free,
forever", a short honest paragraph ("No subscriptions, no paywalls, no
'Pro' — this page exists for those who want to help it grow"), a few
donation platform buttons (GitHub Sponsors, Open Collective, Ko-fi as
quiet outlined buttons), and a footer line reinforcing the promise:
"Donations never unlock features — nothing here is ever paywalled."
**Covers:** planned (stance is real per ADR-008); desktop + mobile.
**Key elements:** the no-paywall statement is explicit copy on the page,
not implied; links go to external platforms — no in-app payment UI, no
amount pickers, no recurring-option pressure.

**P15.7 — Roadmap / changelog page (planned, MAR-098)**
**Prompt:** A plain-language changelog page: the current version at top
("Mariner 0.9 — what's new"), grouped entries by release with friendly
headlines ("Watch together", "Smarter search") each with a one-line
description and a link to details, and a muted "Roadmap" section listing
coming themes as simple cards with no dates promised. Version number
style is quiet and technical; copy is not.
**Covers:** planned (release notes data source exists in the release
pipeline); desktop + mobile.
**Key elements:** entries come from real release notes (never
hand-written per visit); a "what's new since I last checked" highlight
uses a stored last-seen marker; no promises of dates.
