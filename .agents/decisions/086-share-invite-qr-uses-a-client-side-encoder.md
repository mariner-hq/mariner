---
id: 086
title: "The share invite QR uses a client-side encoder"
area: frontend
date: 2026-10-04
status: accepted
enforced_by:
  - web/src/pages/admin/shares/__tests__/ShareQr.test.tsx
---

# ADR-086: The share invite QR uses a client-side encoder

## Rule

An invite link should be joinable by pointing a phone camera at the screen.
That needs a real, scannable QR code, not a decorative pattern.

### Justification (ADR-062)

-   **Why a library?** A correct QR encoder (Reed–Solomon ECC, mode selection)
    is not trivial to reimplement well; the mobile remote's `MockQr` is
    explicitly non-scannable and cannot be reused.
-   **Cost:** `qrcode.react` is a small, focused SVG encoder with no runtime
    network use and no architectural coupling. It is imported **lazily** and
    rendered only once a link exists, so it stays out of the admin chunk and
    the guest bundle entirely.
-   **Alternative rejected:** server-side QR rendering would add a backend
    image route and a second dependency for a purely presentational concern.

## Rule

Any new QR surface (e.g. device pairing) should reuse this encoder via the
shared lazy `ShareQr`/lazy-import pattern rather than adding a second QR
dependency.

## Enforcement

- `web/src/pages/admin/shares/__tests__/ShareQr.test.tsx` — the tests that prove this decision.
