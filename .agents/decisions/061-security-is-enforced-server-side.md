# ADR-061: Security is enforced server-side
The frontend is not a security boundary.

### Rules

-   Never treat frontend validation as authorization.
-   Never place secrets in frontend-accessible code.
-   Never trust client-provided permissions.
-   Safely render untrusted content.
-   Avoid dangerous HTML injection APIs unless explicitly justified.
-   Authentication and authorization remain backend responsibilities.

Frontend checks exist to provide good UX and reduce accidental misuse,
not to enforce trust.
