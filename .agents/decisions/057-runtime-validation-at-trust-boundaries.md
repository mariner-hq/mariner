# ADR-057: Runtime validation at trust boundaries
TypeScript types do not validate runtime data.

Data crossing an untrusted or external boundary must be validated when
correctness or security depends on its shape.

Relevant boundaries include:

-   API responses.
-   URL parameters.
-   Local storage.
-   User input.
-   External integrations.
-   Configuration.

Do not use type assertions as a substitute for runtime validation at
important trust boundaries.
