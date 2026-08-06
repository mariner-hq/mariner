# 01 — Auth & First Run

Session-cookie authentication (MAR-032): login / logout / register, optional
OIDC (MAR-035-era SSO), first-run admin registration, and the parental
PIN-gated session override (MAR-034). Backend fully shipped.

---

**P1.1 — Login page (default)**
**Prompt:** A calm, dark login screen for a self-hosted media server. A single
centered card on a deep navy backdrop with a subtle cinematic vignette and a
soft wave motif. The card holds a small logo mark, "Sign in to Mariner", a
username field, a password field, and a full-width primary sign-in button.
Secondary link: "Sign in with SSO" shown as a quieter secondary button.
**Covers:** standard user, desktop 16:9; variants — mobile portrait (card
full-width, keyboard-aware), SSO not configured (no SSO button).
**Key elements:** username + password only (session cookie, no token UI);
empty/focused field states visible; the SSO button appears only when the
admin configured an identity provider.

**P1.2 — Login page (error state)**
**Prompt:** Same login card, now showing a compact inline alert under the
fields: a warning icon and "Incorrect username or password." The submit
button returns to its resting state. No other content on screen changes.
**Covers:** failed login (401), desktop.
**Key elements:** the message stays generic (no "user doesn't exist");
the user can correct and resubmit from the same screen; nothing implies
account enumeration.

**P1.3 — First-run admin registration**
**Prompt:** The first-launch state of a fresh server: a dark welcome screen
that introduces the server by name and asks the owner to create the admin
account. Fields: display name, username, password with a strength hint, and a
quiet reassurance that "This first account becomes the server admin." A
primary "Create account" button and a subtle background of ocean tones.
**Covers:** zero users exist, desktop; variant — same form inline in the
setup wizard flow (P15.1).
**Key elements:** this screen only appears when no account exists yet;
password minimum length (8+ chars) is shown; no SSO option here — local
admin first.

**P1.4 — OIDC sign-in option**
**Prompt:** A login card with a clear divider: local credentials above, and
below the divider a full-width secondary button labeled "Continue with
[identity provider]" (e.g. Google) with a small provider glyph. Quiet,
uncluttered.
**Covers:** admin has configured OIDC; desktop + mobile variants.
**Key elements:** both auth paths coexist on one screen; clicking the SSO
button leaves Mariner for the provider's login and returns automatically.

**P1.5 — Session expired / re-authentication**
**Prompt:** The login screen again, but with a slim notice banner at the top
of the card: "Your session expired — sign in again to continue." The
backdrop is slightly dimmed as if the app was interrupted mid-use.
**Covers:** stale/expired session cookie on app open; variant — "You were
signed out on another device."
**Key elements:** one-tap sign-in back to where the user was; no data-loss
language, no reset flow — the account is fine, only the session lapsed.

**P1.6 — Parental PIN gate (session override)**
**Prompt:** A modal dialog over a dimmed, blurred poster of the blocked item.
The dialog asks: "This title is above your content limit. Enter the family
PIN to watch for this session." A large centered 4–8 digit PIN entry (dots
as you type), a cancel link, and a subtle "PIN lets this session temporarily
lift the limit" explanation.
**Covers:** restricted item playback attempt by a kid profile; error variant —
wrong PIN shows "That PIN wasn't right" inline; lockout variant after 5
misses: "Too many attempts — try again in 5 minutes" with a countdown.
**Key elements:** override is session-scoped (expires at logout), never a
permanent change; the blocked item's art stays blurred behind the dialog;
the lockout is per-account, so re-login doesn't reset it.
