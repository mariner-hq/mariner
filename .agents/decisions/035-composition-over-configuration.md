# ADR-035: Composition over configuration
Prefer composable component APIs over large collections of boolean flags
and mutually interacting props.

Avoid APIs where many booleans create an implicit state machine.

Prefer meaningful variants and composition:

``` tsx
<Dialog>
    <Dialog.Header />
    <Dialog.Body />
    <Dialog.Footer />
</Dialog>
```

### Rules

-   Boolean props are acceptable for simple, independent behavior.
-   Do not use combinations of booleans to represent complex visual
    variants.
-   Use discriminated unions when props represent mutually exclusive
    states.
-   Prefer composition when callers need materially different
    structures.
