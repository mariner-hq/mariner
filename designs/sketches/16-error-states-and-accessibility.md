# 16 — Error States & Accessibility

Cross-cutting states that every screen can hit, plus the accessibility
treatments. Plain-language errors are a real product goal (MAR-078,
planned); the shipped error model already distinguishes 401/403/404/422/
429/500/502/503 with a stable `{code, message}` envelope.

---

**P16.1 — Not found (404)**
**Prompt:** A quiet full-screen state: the app shell still present, the
content area holding a small wave illustration, "This page drifted
offshore" — a playful but calm 404 line — and a "Back to home" button
plus the actual URL in muted text for the curious. No dead end, no
alarm.
**Covers:** any unknown client-side route; desktop + mobile.
**Key elements:** the shell (nav) stays so the user can navigate away;
the tone matches the brand (playful-maritime, not techy); never shows a
raw server error.

**P16.2 — Forbidden (403)**
**Prompt:** A centered state card: a lock motif, "You don't have access
to this", and one of two plain lines depending on the cause — "Sign in
with an account that can view this" (logged out / wrong account) or
"Ask the server owner for access" (standard user hitting admin).
Buttons: "Sign in" or "Back to home". Calm, specific.
**Covers:** standard-user-on-admin, restricted library, guest token out
of scope; desktop + mobile.
**Key elements:** the copy distinguishes "sign in" from "ask the owner"
cases — the UI can detect which from the error code; never leaks the
existence of hidden content beyond the restriction itself.

**P16.3 — Generic failure (500) with retry**
**Prompt:** A centered state: a soft gear/wave motif, "Something went
wrong on the server", a muted line "This wasn't your fault — the details
were logged", a "Try again" primary button, and a quiet "If it keeps
happening, check the server log" note. The shell remains; content area
only is replaced.
**Covers:** server errors on any page; desktop + mobile.
**Key elements:** 5xx errors show generic copy (per the API design —
details stay server-side); retry is always one tap; the x-request-id
concept exists in logs but is NOT shown here (too technical).

**P16.4 — Connection lost / offline**
**Prompt:** The app with a slim persistent banner under the top bar:
"Can't reach your server — reconnecting…" with a small pulsing dot and a
"Retry now" link. Content below is dimmed if it was mid-load; cached
pages (browse) remain readable. On mobile, the same banner plus a
"Go offline" hint for downloaded titles.
**Covers:** server unreachable, network drop; desktop + mobile; variant —
fully offline mobile state prompting the Downloads page (P14.2).
**Key elements:** the banner is persistent until connection returns, but
never blocks reading cached content; reconnection is automatic with a
manual retry affordance; no modal dialogs for transient drops.

**P16.5 — Plain-language error patterns (planned, MAR-078)**
**Prompt:** A showcase of three inline error messages in the brand style:
(1) streaming — "This title can't play on this device — try a lower
quality" with a retry; (2) metadata — "We couldn't fetch details for
this title — the provider didn't respond" with "Try again later"; (3)
limits — "You've hit the server's rate limit — give it a minute" with a
countdown. Each is a compact inline banner with an icon, a human
sentence, and exactly one next step. No codes, no stack traces.
**Covers:** planned (error-copy pass across the app); desktop + mobile.
**Key elements:** every message names what happened, why it matters, and
what to do — in that order; technical codes are never shown to users;
the pattern is consistent across all surfaces (same component, same
tone).

**P16.6 — Multi-language UI (planned, MAR-088)**
**Prompt:** A settings card: "Language" with a dropdown of interface
languages and a "Match my device" default option, plus a note "Content
subtitles are separate from the interface language." Below, the app in
two sample languages side by side (e.g. English and French) showing the
same home screen with text-length differences gracefully handled —
truncation-safe titles, no broken layouts.
**Covers:** planned (i18n-ready architecture already; MAR-088 swaps the
string module); desktop; variant — locale auto-detection toast ("We
switched the interface to Français — change it in Settings").
**Key elements:** the UI is built on a single strings module — the
designer should verify layouts survive 40% longer German/French strings;
the language picker is per-profile; never mix interface language with
subtitle language.

**P16.7 — Grandparent / high-accessibility mode (planned, MAR-089)**
**Prompt:** The home screen rendered for accessibility: very large
typography, high-contrast text (near-white on deep navy), bold 3px
focus rings, buttons with generous hit areas, and a simplified layout —
one "Continue watching" row and big "Movies / Shows / Search" tiles
instead of dense menus. A toggle in the profile menu ("Easy reading
mode") is visible with the current mode labeled.
**Covers:** planned; any profile (opt-in), desktop + tablet.
**Key elements:** this is a full UI mode, not a CSS hack — navigation is
reduced to the essentials; contrast passes WCAG AA on the dark palette;
nothing is hidden, only re-prioritized — search and browse still exist
one tap away.
