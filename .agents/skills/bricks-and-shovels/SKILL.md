---
name: bricks-and-shovels
description: Drives a feature from task to implementation. Collects the task from the project tracker plus any related docs and context, deeply analyzes the codebase's current state against the task's target, reports a very short findings summary with candidate approaches and rough effort estimates, then lets the human choose between starting implementation or switching to plan mode for a full planning document. Use when the user says /bricks-and-shovels or asks to implement a task end to end with this workflow.
---

# Feature Implementation

Take a feature from a task in `the project tracker` to working code, with two human
checkpoints: one after analysis, one after implementation. The point of the checkpoints
is that the human decides the direction and the agent does the work — never the other
way round.

**Hard rule: never `git commit`, `git push`, create a branch, or open a PR unless the
human explicitly asks for it in this conversation.** Not at the end, not "to be helpful",
not as part of a wrap-up. Editing files is expected; touching git history is not.

## Step 1: Collect references (blocking)

Ask before doing anything else, using plain text questions. Ask for all of these in one
go:

- **Task ID/reference** — required. A MAR-XXX task from `the project tracker`, or a
  freeform description if there is no tracked task yet. Do not proceed without it; if
  the human insists there is no task, ask them to state the requirement in writing and
  treat that text as the task.
- **Related docs** — optional. Any design notes, RFCs, or external documentation links.
- **Related branches or in-progress work** — optional. Anything this builds on,
  conflicts with, or splits from.

Accept "none" for the optional items and move on. Ask once.

### Fetching the references

- **Task**: read the task line from `the project tracker` — each entry there is a
  headline, not a spec. Pull the acceptance criteria, design decisions, and
  out-of-scope notes from the docs that entry references (`https://github.com/mariner-hq/mariner-docs/blob/main/docs/roadmap.md` lanes,
  `docs/`, plans) rather than expecting them inline in the issue.
- **Architecture decisions**: read `.agents/decisions/` in full. Every ADR matters,
  but pay extra attention to the ones that touch the area of the task (layer split,
  error handling, providers, DTOs, services, config integrity, etc.).
- **Current state**: read `.agents/context.md` for the living codebase state — what was
  recently shipped, what is in flight, known issues and gotchas.
- **Related docs**: read any files the human points to. If they mention a doc by name
  but not path, check `docs/` for it.

If a reference is unreachable (missing file, dead link), say so explicitly and ask
whether to proceed without it. Never invent its contents.

## Step 2: Deep codebase analysis

Establish, in this order:

1. **The target** — what the task says must be true when this is done. Write it as
   observable behavior, not as a task list. Where the task is ambiguous, note the
   ambiguity; do not silently pick an interpretation.
2. **The current state** — what the code does today along the path the task touches.
   Read the real files: entry points, the layer that owns the behavior, the data model,
   the tests that currently pin the behavior in place.
3. **The delta** — precisely what has to change to get from one to the other, and what
   is already there and can be reused.

Go wide before going deep. Launch parallel `spawn_agent` calls for distinct areas
(core module, API surface, data model, existing tests, prior art elsewhere in the
workspace) rather than searching serially. Then read the important files yourself.

Things that must be answered before the report, because getting them wrong is expensive
later:

- Which crate and layer should own this behavior, per the workspace conventions
  (`crates/core` for domain logic, `crates/api` for HTTP, `crates/mariner` for wiring).
- Whether an existing helper, pattern, or module already solves part of it.
- Whether the change touches persistence (sqlx migration needed?), a public API contract,
  the config system (`mariner.toml.example` sync required per ADR-015), or telemetry.
- Backward compatibility: what happens to existing data, config files, and API consumers.
- Which existing tests will break, and which are the natural place to extend.
- ADR compliance: which ADRs constrain this change (layer split, error handling,
  providers, DTOs, services, documentation sync, config integrity, etc.).

Verify rather than assume. If a claim matters to the recommendation, check it in the
code. If you could not check it, mark it unverified in the report.

## Step 3: Report back — very short (blocking)

This is a decision aid, not a document. **Do not overwhelm the human.** Hard limits:

- At most 5 observations, one line each.
- At most 3 approaches, at most 2 lines each.
- One estimates table.
- No code blocks, no file dumps, no walls of prose.

Anything that does not fit belongs in the plan document (Step 4a), not here.

```markdown
**<Task ID>: <one-line restatement of the goal>**

Findings
- <observation that changes what we should do>
- <gap, risk, or constraint>
- <existing code that can be reused, or that blocks>

Approaches
1. **<name>** — <what it does, and the trade-off in one clause>
2. **<name>** — <what it does, and the trade-off in one clause>

| | LoC delta | Effort | Complexity |
|---|---|---|---|
| Approach 1 | ~+180 / -40 | ~1 day | Medium |
| Approach 2 | ~+60 / -10 | ~2 hours | Low |

Recommend: <approach>, because <one clause>.
Open question: <only if a real blocker — otherwise omit>
```

Estimates are rough on purpose. Complexity is Low / Medium / High. Effort is in hours or
days, not story points.

Then ask the human to choose:

- **A) Start implementation** — go to Step 4b.
- **B) Switch to plan mode** — go to Step 4a.

If they pick an approach other than the recommended one, or add constraints, take that
as given and do not re-argue the recommendation.

## Step 4a: Plan mode

Produce the full planning document. It is the opposite of Step 3: complete, detailed,
and standalone, so someone who has not read this conversation can pick it up.

Cover, in this order:

1. **Background** — why this exists. The user problem, the task, and links to the
   references gathered in Step 1.
2. **Current state** — how it works today, with diagrams. Use mermaid: an ERD for data
   model changes, a sequence diagram for request/execution flows, a flowchart for
   branching logic. Include the diagrams that clarify; skip the ones that decorate.
3. **Goal** — the target behavior as acceptance criteria, plus explicit non-goals.
4. **Proposed solution** — the chosen approach in detail: crates and modules touched,
   new interfaces and types, data model and migration, API/contract changes, config
   fields (with `mariner.toml.example` sync per ADR-015), feature flag if any. Include
   the alternatives considered and why they lost.
5. **Testing plan** — what is covered by integration tests, what genuinely needs a unit
   test, and the edge cases each one pins down. Follow the testing policy in Step 4b.
6. **Rollout and risk** — backward compatibility, migration path, what could go wrong,
   how it is reverted.
7. **Estimates** — per-phase LoC delta, effort, and complexity, with the sequencing of
   the work.

Save the document under `docs/` when appropriate, otherwise present it in chat and offer
to save it. End by asking whether to implement it now.

## Step 4b: Implementation

Work through the change in the order that keeps the workspace green: data model
(migration first if needed), then core, then API, then the binary crate, then tests.
Use a todo list for anything past a couple of steps and keep it current.

Follow the workspace conventions over any general habit — read the surrounding code and
match it. Key conventions from `AGENTS.md`:

- `crates/core`: runtime-agnostic where possible. `thiserror`-derived enums per module.
  No `anyhow` in core. No `unwrap()`/`expect()` outside `#[cfg(test)]`.
- `crates/api`: Axum only. `anyhow` allowed but must be converted to proper HTTP errors.
- Database: `sqlx::query!` for static queries. Migrations in `migrations/`.
- No `.clone()`-to-satisfy-the-borrow-checker without a comment.
- No `unsafe` without a comment justifying it and a linked issue.
- Every metadata provider implements the common provider trait — no special-casing.
- New config fields must sync `mariner.toml.example`, `MARINER_ENV_VARS`, and tests
  (ADR-015 config-field checklist).

### Testing policy

Testing is mandatory (ADR-013). Favor integration tests and only add unit tests when
genuinely needed for coverage or edge cases. Do not ever write duplicate tests: a case
that is covered by integration tests must not be included in a unit test as well.

Concretely:

- Start from the integration test that exercises the real path. Extend an existing one
  when the behavior belongs there.
- Reach for a unit test only when the case cannot be reached from the integration layer,
  or when it is a fiddly edge case (parsing, boundary values, error mapping) that would
  bloat an integration test to cover.
- Before adding any unit test, name the case it pins down and confirm no integration
  test already covers it. If one does, do not write it.
- Test descriptions state behavior, not implementation.

### Comments policy

Always favour minimal comments: a comment is written in the code **if and only if**,
without this comment, someone will have to spend a decent amount of time trying to
understand why things are done this way.

That means no comments narrating what the code does, no section headers, no restating
the task, no explaining the change to a reviewer. A non-obvious constraint, a
workaround for external behavior, or a subtle ordering requirement qualifies. Nothing
else does.

### Before finishing

Run the verification gate:

```sh
bash scripts/verify.sh
```

This runs `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
and `cargo test --workspace`. Fix what you broke. If something fails for reasons that
predate your change, say so rather than quietly leaving it.

### After completing

- Update `.agents/context.md` with current state (terse, no bloat).
- Move the finished issue to Done in the project tracker.
- Sync all related documentation: `mariner.toml.example` for any new config fields,
  `docs/architecture.md` for any architecture-affecting change, `docs/benchmarks.md` for
  new performance data, `README.md` for any user-facing feature changes.

## Step 5: Wrap up (blocking)

Short summary, then hand control back:

```markdown
**Done: <one-line what now works>**

How: <2-3 sentences on the approach actually taken and anything that changed
relative to the plan.>

Changes: <N> files, ~+<X> / -<Y> lines
- `path/to/main-file.rs` — <what changed>
- `path/to/test-file.rs` — <what it covers>

Verified: <verify.sh, specific cargo commands that were run and passed>
Not verified: <what still needs a human — omit if nothing>
```

Then ask what to do next: manual testing (give the exact steps to reproduce it locally),
commit, push, open a PR, or keep iterating.

**Do not commit or push. Wait for the human to say so.** When they do, follow the
workspace's conventions for commits and branches.
