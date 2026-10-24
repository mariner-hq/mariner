---
id: 050
title: "Styling follows the design system"
status: accepted
area: frontend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-050.sh
---

# ADR-050: Styling follows the design system

## Rule

The design system is the source of truth for visual tokens.

### Rules

-   New design tokens must be added to the design system and CSS token
    layer together.
-   Components should not depend on feature-specific styling conventions
    that duplicate the design system.

Sanctioned carve-out — dynamic values no static utility can express:

-   Named rules/`@utility`s in `web/src/index.css` (`transition-fade-hide`,
    `transition-height`, `transition-width`, `transition-right`,
    `.w-fill`/`.l-fill`/`.l-fill-left`/`.w-fill-width` driven by `--fill`
    custom properties, `.trickplay-preview` driven by `--preview-*`/`--sprite-*`
    custom properties, `subtitle-anchor-high/low`, `z-overlay`, `max-w-subtitle`,
    `w-mini-player`, `max-w-mini-player`, `volume-slider`). Components set
    only CSS custom properties via `cssVars` (`lib/utils.ts`) — never inline
    layout properties and never arbitrary-value utilities.
-   Every such addition MUST also update `designs/design-system.md` in the
    same change — a code-only carve-out is a silent workaround.

> Amended 2026-08-20: `.volume-slider` was dropped from this list when the
> volume control went horizontal; restored the same day for the vertical
> layout (`writing-mode: vertical-lr` + `direction: rtl`, min at the bottom,
> dragging up is louder).

Styling rules should protect consistency without preventing legitimate
one-off design work.

## Enforcement

- `scripts/adr/guards/adr-050.sh` — enforces this decision.
