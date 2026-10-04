# ADR-032: Monorepo verification is change-scoped
Verification should be proportional to the changed surface.

### Rules

-   Rust-only changes run the Rust gates.
-   Web-only changes run the web gates.
-   API/OpenAPI changes run the relevant Rust gates and the frontend
    type/lint gates.
-   `scripts/verify.sh --all` remains available for release validation
    or broad changes.
-   CI may run the full gate regardless of local scope.
-   A task's declared scope should guide which checks are expected
    before completion.

Change scoping must never be used to skip a gate that is relevant to the
changed behavior.
