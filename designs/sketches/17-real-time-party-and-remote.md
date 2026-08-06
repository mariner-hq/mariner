# 17 — Real-Time, Party Mode & Remote

Shared live experiences: watch-together party mode (MAR-049), household
presence (MAR-058, overlaps file 09), one-tap send-to-TV handoff
(MAR-057), QR device pairing (MAR-052), and the gesture-based mobile
remote (MAR-083). All planned — but the SSE bridge they build on is
shipped (MAR-048).

---

**P17.1 — Party mode — session & ready check (planned, MAR-049)**
**Prompt:** A "Watch together" sheet opened from an item or the presence
strip: the title's poster at top, a row of invited profiles' avatars with
ready-check circles (filled = ready), an "Invite" add-avatar button, a
countdown ("Starting in 15s — waiting for Mom") and a primary "I'm ready"
button that flips to a filled state. A quiet "Everyone ready — starting"
moment right before playback begins.
**Covers:** planned (server-authoritative session, ready-check start
gate); desktop + mobile; variant — session invite toast on other devices
("Mom invited you to watch Dune" with Join / Decline).
**Key elements:** the server holds the session — the UI is a view of it,
not a peer protocol; the ready gate is explicit (playback starts when
all invited are ready or the countdown ends); anyone can leave at any
time without killing the room.

**P17.2 — Party mode — in-session overlay**
**Prompt:** The player with a subtle party overlay: a small avatar stack
in the top-right ("3 watching"), a tiny "synced" badge with a sync icon,
and — when someone pauses or seeks — a momentary pill "Mom paused the
movie" with a "Resume together" button. The video itself is never
obscured; the overlay is translucent and auto-hides.
**Covers:** planned; desktop; variant — mobile shows the same stack
bottom-left for thumb reach; a "leave" quiet action at the stack's edge.
**Key elements:** sync state is server-authoritative — the UI only
renders what the session broadcasts; the "Resume together" action
re-syncs everyone without restarting the video; presence here is
explicitly opted-in (party participants only).

**P17.3 — QR device pairing (planned, MAR-052)**
**Prompt:** A "Pair a device" screen: a large QR code on the left with the
server's pairing name and a short numeric code beneath it, and on the
right a quiet explanation — "Scan with your phone's camera to connect it
to this server." A "Show on TV" variant frames the same QR full-screen
for a TV. Below: a small list of paired devices with a revoke affordance.
**Covers:** planned (pairs the mobile app / remote to the server);
desktop + TV-sized variant.
**Key elements:** pairing tokens are short-lived — the QR shows a
countdown ("Expires in 4:00") with a refresh affordance; a paired device
is revocable from this screen; the flow never requires typing a URL.

**P17.4 — Gesture-based remote control (planned, MAR-083)**
**Prompt:** A phone screen acting as a remote: a large gesture pad —
swipe up/down = volume, left/right = seek, tap = pause/play — with a
slim on-screen hint row ("Tap · swipe · drag") and a live "Now playing"
card at the bottom (thumbnail, title, progress bar). The pad is the hero;
buttons are minimal. A small cast icon in the corner shows the target
screen.
**Covers:** planned; mobile portrait; variant — landscape with the pad
split into two zones (left volume, right seek).
**Key elements:** gestures map 1:1 to player controls with visible
feedback (volume % and timestamp pop on screen); the remote only controls
what the user is currently casting/playing; an explicit "disconnect"
affordance exists.

**P17.5 — Now-playing mini card (phone as remote)**
**Prompt:** A compact card view for a phone: thumbnail left, title and
progress bar center, and three controls right (previous, play/pause,
next) plus a small queue count. It sits at the bottom of the phone's app
and expands to the full remote (P17.4) on tap. Dark, thumb-friendly,
consistent with the player's iconography.
**Covers:** planned; mobile portrait; variant — the same card pinned
above the bottom nav on the phone while controlling a TV session.
**Key elements:** the card reflects the actual playing item from the
server (no local state guessing); tapping expands to full controls; the
queue count links to the session's queue (party mode awareness).
