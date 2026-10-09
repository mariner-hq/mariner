# 14 — Downloads & Offline

Offline download / mobile-sync support. Backend shipped (MAR-046):
source-aware quality ladder (shared with HLS), optional subtitle burn-in
from the item's existing tracks, per-device tracking, TTL-based expiry,
Range serving. The user downloads list is real (`GET /api/v1/downloads`
with item titles, quality and expiry) and the dialog selects a real tier
and subtitle track.

**P14.1 — Download dialog**
**Prompt:** A modal "Download for offline" from an item's overflow menu:
the title's poster at top, a device selector ("This phone", or a
dropdown of previously used device names), a quality picker populated
from `GET /items/{id}/download/options` (the source-aware ladder), an
optional "Burn in subtitles" picker (the item's servable tracks, or
None), and a "Start download" button. After starting, the button shows a
brief success state.
**Covers:** shipped; desktop + mobile; variant — already-downloaded state
("Downloaded — expires in 2 days" with a Manage link).
**Key elements:** the device id is the anchor of the downloads list — the
UI should make "this device" the default and never hide the concept;
expiry is surfaced upfront, not as a surprise later.

**P14.2 — Downloads manager**
**Prompt:** A "Downloads" page listing each cached item — title, quality,
size, an expiry line ("Expires in 3 days"), and a delete action. Empty
state: a download-cloud illustration and "Downloads appear here — grab a
title for offline watching."
**Covers:** shipped (list, delete, serve); desktop; variant — mobile:
bottom-sheet list, tap-to-play opens the offline player.
**Key elements:** the file is served from cache (Range support) — playback
works with the network off; expired items are marked and re-downloadable,
never silently gone mid-watch; delete is one tap.

**P14.3 — Download completion notification**
**Prompt:** A system-style toast sliding in from the top-right: a small
thumbnail, "Ready for offline — Dune is downloaded" and a "Play" action,
dismissible and auto-fading. Dark, rounded, unobtrusive.
**Covers:** planned; desktop; variant — on mobile, a native-style
notification banner instead.
**Key elements:** completion is announced once, quietly; tapping Play
opens the cached file; the toast never covers the player controls.
