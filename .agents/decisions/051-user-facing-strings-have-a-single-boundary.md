# ADR-051: User-facing strings have a single boundary
User-facing copy should be easy to locate and replace when
internationalization is introduced.

### Rules

-   User-facing strings belong in the existing strings module rather
    than being scattered through JSX.
-   Do not concatenate user-facing sentences manually when interpolation
    can preserve translation flexibility.
-   Use `Intl` for dates, numbers, and relative-time formatting.
-   Do not introduce an i18n framework until there is a concrete need
    for one.

This rule prepares the codebase for i18n without prematurely introducing
an i18n architecture.
