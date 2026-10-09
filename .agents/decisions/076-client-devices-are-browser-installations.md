# ADR-076: Client devices are browser installations, not physical machines
MAR-096 added a **device** as the unit the device list shows. A device groups
the sessions from one client installation so six logins from the same browser
render as one entry, not six.

### Decision

1. **A device is a browser/app installation, identified by a server-issued
   opaque token.** On the first login the server mints a `mariner_device`
   token, stores a `devices` row, and sets it as a long-lived HttpOnly cookie
   (native apps may send it as the `X-Mariner-Device` header). Subsequent
   logins presenting that token reuse the device. Lookup is scoped to the
   account, so a token from another account on a shared browser mints a fresh
   device rather than leaking across accounts.
2. **The device token is not an auth credential.** It only links a new session
   to a device; the session token still authenticates every request. A forged
   token can at worst mislabel a device, never grant access.
3. **The web cannot identify a physical machine across browsers.** Without
   fingerprinting (unreliable, privacy-hostile, defeated by tracking
   protection) two browsers on one machine cannot be auto-linked. The design is
   therefore per-browser identity plus an explicit **merge**: the user selects
   "merge into another device", the source's sessions are re-pointed at the
   target, and the source is hidden (never destroyed). This is the honest
   trade-off, documented rather than hidden.
4. **`sessions.device_id` is nullable and `ON DELETE SET NULL`.** Deleting a
   device must never delete session history; existing device-less sessions
   (pre-feature, or tests that mint a bare session) stay valid.
5. **Last active is real.** `sessions.last_seen_at` is touched by the request
   middleware at most once per session per 5 minutes, off the request path via
   the low-priority write lane, and rolled up to `devices.last_seen_at`. The
   admin users list's "Last active" now reads a real value (previously it was
   derived from the newest session's `created_at`).
6. **Label is cosmetic and dependency-free.** A small internal User-Agent
   parser yields platform/browser/model for the display label; an unrecognised
   agent renders a generic entry. No fingerprinting, no new dependency
   (ADR-062).

### Deferred

- **Native true hardware id.** Native apps will supply a stable device id into
  the same model (`kind = ios|android|tv`, header-sourced) — the entity is
  designed to accept it; only the source of the token changes.
- **Trusted-device policy** (skip PIN on trusted devices) — not needed yet.
