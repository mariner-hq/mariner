# ADR-063: Production readiness is behavior-based
A feature is production-ready when its relevant behavior and risks have
been addressed, not when a generic checklist has been mechanically
satisfied.

Depending on the feature, completion may include:

-   Type checking.
-   Linting.
-   Tests.
-   Accessibility review.
-   Loading/empty/error states.
-   Security review.
-   Performance review.
-   Observability.
-   Successful CI verification.

Only checks relevant to the feature need to be performed.
