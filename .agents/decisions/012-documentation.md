# ADR-012: Documentation
Keep in-code comments short and to the point without losing context. It
is acceptable to write longer in-code comments if needed, but prefer
shorter versions of descriptions. Refrain from mentioning other brands
(tools and services) unless 100% necessary -- even then, mention them in
docs (`.md` files), not in-code comments, unless truly needed.

Inline (`//`) comments are reserved for non-obvious intent, constraints,
or tradeoffs; delete a comment that merely restates the code. Do not
reference task or decision identifiers (`MAR-XXX`, `ADR-XXX`, issue
numbers) in code comments -- those live in `.agents/decisions/`,
`.agents/tasks/TASKS.md`, and `docs/`.

**Amendment (2026-08-16):** *citing* a task/decision identifier in a code
comment is permitted when it explains *why* code exists or where a
documented trade-off lives (e.g. "the composite browse index awaits the
ADR-009 benchmark pass"); the prohibition targets comments that *duplicate*
the documentation's content. A comment that only restates a rule already
written down elsewhere should reference it, not re-explain it.

Later on, all written comments will be used to generate our docs, so
we must ensure that upon completing any task, we do a quick check that
all documentation points are updated (rust files, and markdown files).

### Doc map -- where documentation lives (amended 2026-08-05)

`docs/README.md` is the **index** -- every doc is reachable from it, and
any task that adds or moves a doc must update it. The docs are organized by
reader role (run it / build a client / contribute), and **each doc has a
bounded job**:

| Doc | Job -- the only thing it may contain |
|---|---|
| `docs/architecture.md` | The system's **stable shape**: crate rules, ERD, data flows, config resolution, error mapping, repository pattern, deferred gaps. Structural truth only -- **no feature-recap sections** |
| `docs/api-getting-started.md` | Client-facing API guide (auth, pagination, walkthrough, versioning) |
| `docs/deployment.md` | Docker + single-binary deployment paths, the ffmpeg decision |
| `docs/remote-access.md` | TLS/proxy/tunnel setup and the `trusted_proxies` story |
| `docs/benchmarks.md` | Measured performance data (ADR-009) |
| `docs/metadata-provider.md` | Verified provider research -- limits, ship/defer status |
| `docs/features/<name>.md` | Feature deep-dives that need prose beyond the OpenAPI spec (created by the shipping task, linked from the index) |
| `docs/plans/` | Active plans only; plans of shipped tasks move to `docs/plans/archive/` |
| `.agents/context.md` | Living task history and current codebase state -- **not** a doc for readers |

### `docs/architecture.md` must stay in sync -- but only its own scope

`docs/architecture.md` reflects the **current** state of the system's stable
shape. Any task that changes one of these areas must update the
corresponding diagram or section -- **and nothing else there**:

| If your task changes… | Update this in `docs/architecture.md` |
|---|---|
| Database schema (migration) | §3 Entity Relationship Diagram |
| Scanner behaviour or phases | §7 Scanner Architecture |
| Metadata provider trait or a provider impl | §6 Metadata Provider Architecture |
| Error types, status-code mapping, or `ApiError` | §9 Error Architecture |
| Crate dependencies or workspace structure | §2 Crate Architecture |
| Config fields, env vars, or precedence rules | §8 Configuration Resolution |
| Data flow between layers | §4 Metadata Resolution Flow or §5 Request Lifecycle |
| Deferred gaps are closed or new ones introduced | §11 Current Gaps |
| Repository function signatures or module structure | §10 Repository Pattern |

### The no-bloat rule

- **Never append a feature-history section to `docs/architecture.md`.**
  A feature that needs prose beyond the OpenAPI spec gets
  `docs/features/<name>.md` (created by the task that ships it, linked from
  `docs/README.md`); `architecture.md` gets at most a schema entry and a
  one-line pointer.
- **API surface is documented by the code** (utoipa annotations →
  `/api/v1/openapi.json`) and the getting-started guide. Do not duplicate
  endpoint docs in markdown.
- **Task history is `.agents/context.md`'s job.** Markdown docs describe
  the system as it is, not the story of how it got there.
- **A doc that a reader can't reach from `docs/README.md` is a mistake.**
  Every new doc gets an index entry in the same task.

This is not optional -- an outdated diagram is worse than no diagram.
Treat it the same way you treat `mariner.toml.example`: if the real
system changed, the doc must change with it.

**Amendment (2026-10-03):** the ADR series moved from a single
`.agents/decisions.md` to one file per decision under `.agents/decisions/`,
with an index in `decisions/README.md`. The path above was repointed; the
decision's content is otherwise unchanged.
