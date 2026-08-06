# 14 — Downloads & Offline

Offline download / mobile-sync support. Backend shipped (MAR-046): fixed
720p transcode profile, per-device tracking, TTL-based expiry, Range
serving.

---

**P14.1 — Download dialog**
**Prompt:** A modal "Download for offline" from an item's overflow menu:
the title's poster at top, a device selector ("This phone", or a
dropdown of previously used device names), a quality note ("720p — best
balance of size and quality", the shipped fixed profile), an estimated
size line, and a "Start download" button. After starting, the button
state becomes an in-progress ring with "Converting 42%…" (the transcode
step) then "Saving…".
**Covers:** shipped; desktop + mobile; variant — already-downloaded state
("Downloaded — expires in 2 days" with a Manage link).
**Key elements:** the device id is the anchor of the downloads list — the
UI should make "this device" the default and never hide the concept;
size estimates come from the real transcode profile; expiry is surfaced
upfront, not as a surprise later.

**P14.2 — Downloads manager**
**Prompt:** A "Downloads" page grouped by device: each device a section
header (icon + name + storage used), below it rows of downloaded items —
thumbnail, title, size, an expiry line ("Expires in 3 days"), a play
button, and a delete action. A "Downloading" tab/section shows in-flight
items with progress. Empty state: a download-cloud illustration and
"Downloads appear here — grab a title for offline watching."
**Covers:** shipped (list per device, delete, serve); desktop; variant —
mobile: bottom-sheet list, tap-to-play opens the offline player.
**Key elements:** the file is served from cache (Range support) — playback
works with the network off; expired items are marked and re-downloadable,
never silently gone mid-watch; delete is one tap with an undo toast.

**P14.3 — Download completion notification**
**Prompt:** A system-style toast sliding in from the top-right: a small
thumbnail, "Ready for offline — Dune is downloaded" and a "Play" action,
dismissible and auto-fading. Dark, rounded, unobtrusive.
**Covers:** shipped; desktop; variant — on mobile, a native-style
notification banner instead.
**Key elements:** completion is announced once, quietly; tapping Play
opens the cached file; the toast never covers the player controls.
