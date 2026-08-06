# 07 — Video Player

The most design-heavy surface. Direct play (MAR-027), HLS adaptive
bitrate (MAR-031), subtitles (MAR-030), trickplay seek previews (MAR-044),
resume/next-up (MAR-025) are shipped. Skip intro/credits (MAR-045), chapter
jump (MAR-070), transcode-reason transparency (MAR-050), recap (MAR-059),
and casting (MAR-075/057) are planned.

---

**P7.1 — Player chrome (playing state)**
**Prompt:** A full-bleed dark video player. The video fills the frame; a
slim control overlay fades in on hover: centered play/pause, a seek bar with
a buffered indicator and time counters (elapsed / total), volume on the
left, and on the right a settings gear, subtitle toggle, picture-in-picture
and fullscreen icons. The title and a subtle "Watching on TV" / device line
sit in the top-left corner. Controls are minimal, elegant, and auto-hide.
**Covers:** shipped; desktop; variants — paused state (controls stay, big
center play button), mobile (controls thumb-spaced, no PiP on iOS).
**Key elements:** controls vanish when idle (mouse still); the seek bar is
the same component the trickplay hover extends (P7.3); double-click
fullscreen; keyboard shortcuts exist but are never shown as UI clutter.

**P7.2 — Resume dialog**
**Prompt:** A small dialog over the dimmed start of the video: "Welcome
back — resume from 12:34?" with two buttons — "Resume" (primary) and
"Start over" (secondary) — and a third quiet link "Play from beginning
every time". The still frame behind is at the resume moment.
**Covers:** shipped (playback state exists); desktop; variant — TV show
episodes: "Start S1E2?" vs "Play next episode".
**Key elements:** appears on play when a saved position exists above the
5% floor; dismissing without choosing starts from the beginning; the
"always resume" preference is remembered per profile.

**P7.3 — Trickplay seek-bar previews**
**Prompt:** The player in scrub mode: the seek bar hovered, and above it a
floating thumbnail strip — several small frames from the video laid out
horizontally with a bright marker showing the scrub position and a
timestamp ("1:04:22"). The main video dims slightly while scrubbing.
**Covers:** shipped (sprite-sheet endpoint exists, MAR-044); desktop;
variant — thumbnails absent (items without trickplay data: the strip is
just the timestamp).
**Key elements:** thumbnails track the cursor position in near real time;
releasing the cursor seeks to that frame; the strip never blocks the seek
bar itself.

**P7.4 — Subtitle selection menu**
**Prompt:** The settings panel open with "Subtitles" selected: a list of
tracks — language names with "forced" or "CC" badges, a "None/Off" entry
at top, and the currently active track marked. A small "Subtitle style"
row below (planned defaults link, MAR-071). A sample of text styling
appears behind the panel on the dimmed video.
**Covers:** shipped (track list + WebVTT serving); desktop; variant —
mobile bottom sheet.
**Key elements:** language labels are human-readable (English, Français),
with ISO codes as secondary text; forced tracks are marked; selecting a
track applies instantly without closing the menu.

**P7.5 — Audio track selection**
**Prompt:** The settings panel with "Audio" selected: a list of audio
tracks (language + channel count, e.g. "English 5.1"), with a separate
sub-list or badge for audio-description tracks (AD) where present. The
active track is marked.
**Covers:** shipped (track discovery via probe); audio-description support
is planned (MAR-064) — design the AD badge now.
**Key elements:** AD tracks are distinguishable at a glance; switching
applies to the current playback immediately.

**P7.6 — Quality selector + transcode-reason transparency**
**Prompt:** The settings panel with "Quality" selected: a radio list —
Auto (recommended), 1080p, 720p, 480p — and beneath it a small info row:
"Streaming 720p — transcoding because this device can't play HEVC." with a
subtle "Why?" affordance that expands a one-line plain-language reason.
**Covers:** quality ladder shipped (HLS tiers, MAR-031); the reason
disclosure is planned (MAR-050); desktop; variant — direct play (no
transcode): the row reads "Playing original file — no conversion needed".
**Key elements:** "Auto" is the default; the reason line is honest,
specific, and never jargon ("codec" is explained); no shame-language —
this is informative, not an apology.

**P7.7 — Skip intro / credits (planned, MAR-045)**
**Prompt:** The player with a floating pill button in the bottom-right,
above the controls: "Skip Intro" with a small fast-forward glyph and a
countdown ("Skip Intro · 5s"). A second variant shows "Skip Credits" at
the end of an episode. The pill is translucent, rounded, and disappears
after a few seconds of non-interaction.
**Covers:** planned (marker-based, chapter detection); desktop + mobile.
**Key elements:** the button appears only when markers exist — never a
guess; skipping is instant and non-destructive (no auto-skip toggle shown
in v1); countdown auto-dismisses.

**P7.8 — Chapter jump list (planned, MAR-070)**
**Prompt:** The settings panel with "Chapters" selected: a vertical list of
chapter entries — title, timestamp — with the current chapter highlighted
and a playhead line down the left. Scrolling the list scrubs a small
preview frame on the right.
**Covers:** planned (marker data from probe); desktop; variant — chapter
strip along the seek bar (hover shows chapter boundaries as tick marks).
**Key elements:** chapters come from embedded marker data (and later manual
markers); tapping a chapter seeks and closes the panel.

**P7.9 — End-of-playback / next-up card**
**Prompt:** The video has ended; the frame shows a dark overlay with a
"Next up" card: the next episode's thumbnail, title, episode number,
runtime, a countdown ("Starting in 10s"), a "Play now" button, and a small
"Autoplay next" toggle. A "Back to browse" quiet link sits below. If
nothing is next, a simple "You've finished this title" card with related
posters instead.
**Covers:** shipped (next-up logic, MAR-025); desktop + TV-sized variant.
**Key elements:** countdown is cancellable with one tap; the autoplay
toggle persists per profile; for movies, the card suggests related content,
not "next episode".

**P7.10 — Pre-resume recap (planned, MAR-059)**
**Prompt:** Before a TV episode resumes, a brief "Previously on…" card:
three stills in a row with short captions ("Last time: the crew reached the
coast"), a "Skip recap" link, and a "Start episode" button. Spoiler-safe,
calm, skippable in one tap.
**Covers:** planned (metadata-sourced, non-AI); desktop + mobile.
**Key elements:** recap is short and skippable; it never auto-plays; no
episode is held hostage — "Start episode" is always the fastest path.

**P7.11 — Cast to device / send to TV (planned, MAR-075/057)**
**Prompt:** A "Cast" overlay opened from the player: a list of devices on
the network — each row a device icon, name, and a connection state
("Living room TV", "Bedroom Chromecast"). The current player shows
"Playing on this browser". A footer note: "Devices appear when they're on
the same network."
**Covers:** planned; desktop; variant — a one-tap "Send to TV" action from
the mobile app row/player (MAR-057).
**Key elements:** device discovery is real network discovery — no fake
devices; connecting moves playback without restarting it; a "Stop casting"
state returns control to the browser.

**P7.12 — Player error & buffering states**
**Prompt:** Three calm player states: (1) buffering — a subtle spinner over
the dimmed frame with "Loading…"; (2) play failure — "This title can't
play on this device" with plain-language reason and two actions: "Try
lower quality" and "Report a problem"; (3) connection lost — the frame
freezes, a banner reads "Connection lost — reconnecting…" with a manual
"Retry" button.
**Covers:** shipped error surfaces; desktop + mobile.
**Key elements:** every failure offers a next step; no raw error codes or
exception text; "Try lower quality" directly switches the transcode tier;
the player never drops the user to a blank page.
