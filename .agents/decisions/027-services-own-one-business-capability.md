# ADR-027: Services own one business capability
Each service should represent one business capability.

Examples:

- `ScannerService`
- `LibraryService`
- `MetadataService`

Avoid "mega services" that gradually absorb unrelated responsibilities.

If a service begins handling multiple independent capabilities, split it into smaller services before complexity accumulates.

Service boundaries should reflect business concepts rather than implementation details.
