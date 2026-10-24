---
id: 049
title: "Accessibility is part of completion"
area: frontend
date: 2026-10-04
status: accepted
enforced_by:
  - scripts/adr/guards/adr-049.sh
---

# ADR-049: Accessibility is part of completion

## Rule

Accessibility is a functional requirement.

### Rules

-   Prefer semantic HTML.
-   Interactive controls must be keyboard accessible.
-   Form controls require accessible labels.
-   Icon-only controls require accessible names.
-   Dialogs and dynamic UI must manage focus appropriately.
-   Do not use color as the only mechanism for communicating meaning.
-   Respect reduced-motion preferences.
-   Use the existing design-system primitives when they already provide
    accessible behavior.

Every new screen should receive a basic keyboard and focus review before
completion.

## Enforcement

- `scripts/adr/guards/adr-049.sh` — verifies accessibility rules are wired; `scripts/verify/web-lint.sh` — accessibility rules (jsx-a11y recommended) are enforced in web lint.
