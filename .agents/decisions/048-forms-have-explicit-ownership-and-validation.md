# ADR-048: Forms have explicit ownership and validation
Forms should have a clear owner for their state and validation.

### Rules

-   Client validation exists for user experience; it never replaces
    server validation.
-   Submission state must prevent accidental duplicate operations where
    necessary.
-   Server validation errors must be representable in the UI.
-   Form controls must use semantic labels and accessible error
    relationships.
-   Do not scatter one form's state across unrelated global stores.

Use a form library only when the form complexity justifies it; simple
forms should remain simple.
