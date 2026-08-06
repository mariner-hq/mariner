# 11 — Admin — Libraries, Scanning & Storage

Library setup, scan triggers/progress, schedules, storage health, backup/
restore, import, duplicates, migration. **Mostly planned** — the library↔
path model, scan-trigger endpoint, and library CRUD are backlog items
(MAR-077, MAR-092, MAR-067, MAR-084, MAR-090, MAR-061, MAR-060, MAR-072);
the enrichment engine they drive is shipped (MAR-024).

---

**P11.1 — Libraries list**
**Prompt:** An admin page of library cards: each card shows the library
name, a type badge (Movies / TV / Music / Other), the folder path in muted
monospace, an item count, and a status line ("Last scan 2h ago" / "Never
scanned"). Card menu: Edit, Scan now, Schedule, Delete. A dashed "Add
library" tile leads the list.
**Covers:** planned (library CRUD); desktop; variant — mobile stacked
cards.
**Key elements:** scan status is always visible (idle / scanning / last
result); "Scan now" is one click and shows progress (P11.3); delete warns
it only removes the library entry + metadata pointers, never the media
files.

**P11.2 — Add / edit library**
**Prompt:** A form: library name, type selector (Movies / TV / Music /
Other — as a friendly chip row), and a folder path field with a "Detect
folders" helper that lists common media folders it found on the server
(with sizes). A note: "Mariner scans this folder and subfolders — files are
never moved or modified." Save / Cancel.
**Covers:** planned; desktop; variant — edit mode (path read-only after
creation, migration offered instead — P11.6).
**Key elements:** path detection is real (filesystem probe), never fake;
type selection drives metadata providers (Movies→TMDb, TV→TVDb,
Music→MusicBrainz) — no provider UI here, keep it hidden.

**P11.3 — Scan progress (guided, plain-language)**
**Prompt:** A scan-in-progress screen: a large gentle progress ring or bar
with a plain-language stage line that changes as the scan proceeds —
"Finding files…", "Reading 40 of 120 movies…", "Fetching posters and
details…", "Almost done". Below, a live counter of items found and a
cancel button. The tone is calm and explanatory — this is a guided moment
(MAR-092), not a debug console.
**Covers:** planned (bulk scan + enrichment endpoints); desktop; variant —
a compact progress chip in the top bar for background scans ("Scanning…
142 files").
**Key elements:** stages map to real phases (walk → probe → enrich →
trickplay); progress updates live (SSE); cancel is safe (already-scanned
items persist); failures are summarized at the end in plain language
("4 files couldn't be read").

**P11.4 — Per-library scan schedule (planned, MAR-067)**
**Prompt:** A schedule editor card: a toggle "Scan automatically", a
frequency picker (Daily / Weekly / custom), a time-of-day picker, and a
weekday multi-select for weekly mode. A quiet "last scan" reference line.
**Covers:** planned; desktop; variant — mobile.
**Key elements:** schedules are per-library, not global; the UI only offers
modes the backend supports (daily/weekly in v1); a "Scan now anyway"
button always sits beside it.

**P11.5 — Storage & health dashboard (planned, MAR-084)**
**Prompt:** An admin dashboard in plain language: a capacity card per
library (a horizontal bar with used/free and a "75% full" label), a server
card (uptime, version, memory, CPU as gentle meters), and a media-card
(healthy files vs flagged files with a "View details" link to the health
check P12.4). Copy reads like a person explaining, not a monitoring tool.
**Covers:** planned; desktop; variant — a "storage is getting full" alert
banner variant in the accent color.
**Key elements:** no jargon meters with unexplained units — "12.4 GB used
of 500 GB"; thresholds are plain ("Less than 10% free"); clicking a bar
opens the folder in the file list if available.

**P11.6 — Backup / restore wizard (planned, MAR-090)**
**Prompt:** A two-step wizard: step 1 "Backup" — choose what to include
(metadata, users, watch history, settings) with a size estimate, then a
"Create backup" button producing a downloadable file; step 2 "Restore" —
drop a backup file or pick one from disk, a preview of what it contains,
and a "Restore" action with an explicit warning that current data will be
replaced. Plain language throughout.
**Covers:** planned; desktop; variant — restore-in-progress screen with a
progress bar.
**Key elements:** backup is one file, one action; restore has a visible
confirmation (destructive); media files themselves are never part of
backups — copy is explicit about that.

**P11.7 — Import wizard from Plex / Jellyfin / Emby (planned, MAR-061)**
**Prompt:** A three-step wizard: (1) source picker — three server cards
(Plex, Jellyfin, Emby) with logos; (2) connection — server URL + token/
credentials fields with a "Connect" test button; (3) mapping — a preview
list of source libraries with checkboxes to import (watch history,
favorites, collections) and a "Start import" button with a progress
screen after.
**Covers:** planned; desktop; variant — import-complete summary with
counts ("142 movies imported · 38 watch states restored").
**Key elements:** credentials never persist after the wizard; the import
is additive — it never overwrites existing metadata without asking; the
"connect" step validates before proceeding.

**P11.8 — Duplicate detection & merge (planned, MAR-060)**
**Prompt:** A list of duplicate groups: each group shows two or more poster
cards side by side with file paths and sizes below, and a "Merge" action
that collapses them (keep one metadata record, mark the others as
duplicates). A header explains "These look like the same title in
different files." A per-group dismiss.
**Covers:** planned; admin; desktop; variant — merge confirmation dialog
("Keep file A as the primary copy?").
**Key elements:** detection is heuristic — every suggestion is confirmable
or dismissible, nothing merges silently; sizes/paths make the choice real;
merged duplicates don't show in browse anymore.

**P11.9 — Storage move / migrate helper (planned, MAR-072)**
**Prompt:** A "Move library" flow: current path shown, a new path field, a
mode choice — "Move files" (server copies/moves media) vs "Update path
only" (you moved files yourself) — and a "Check" button that verifies the
destination has room. A progress screen follows: "Moving 214 files…" with
a per-file counter and a safe-cancel that resumes later.
**Covers:** planned; admin; desktop.
**Key elements:** the check step is real (free space vs library size);
"update path only" skips file movement but re-scans; after the move the
old path is marked missing, not deleted.
