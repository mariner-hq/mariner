# Issue tracker: It's a Plan

Issues for this repo live in It's a Plan, project key `MAR`. The project is
reached through the `itsaplan` MCP server.

## Conventions

- Issue identifiers are `MAR-<number>`.
- Use the `itsaplan` MCP tools to read, create, and update issues.
- Project columns are Backlog, Todo, In Progress, Done, and Canceled. Use the
  column's `stateType`, not its display name.
- Area labels: `backend`, `db`, `docs`, `infra`, `media`, `security`, `web`.
- Workflow labels: `blocked`, `deferred`, `needs-spec`, plus the triage labels
  in `triage-labels.md`.
- External pull requests are not a triage request surface.

## When a skill says "publish to the issue tracker"

Create an issue in project `MAR` with the `itsaplan` MCP tools.

## When a skill says "fetch the relevant ticket"

Resolve `MAR-<number>` with `get_issue_by_number`.
