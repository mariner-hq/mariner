# ADR-049: Accessibility is part of completion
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
