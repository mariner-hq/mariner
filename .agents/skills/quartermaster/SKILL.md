---
name: quartermaster
description: Drafts a project-tracker ticket from a title and a short description, filling the gaps from the code, docs, and tracker with clearly-labelled proposals (spikes stay short, bugs get reproduction steps, everything else gets a description and crystal-clear acceptance criteria), then presents the exact draft for the human to instruct, review, adjust, and approve before it is created. Use when the user says /quartermaster or asks to create, file, or draft a ticket.
---

# Quartermaster — Nothing Boards Without a Manifest

On a working ship the quartermaster keeps the manifest: every crate that comes
aboard is counted, described, and signed for before it goes in the hold. No
manifest, no cargo. This skill is the same discipline for the backlog. A title
and a line of description are the crate; the drafted ticket is the manifest; the
human signs it; only then does the issue enter the tracker. A ticket that lands
without a manifest is cargo nobody can account for.

A good quartermaster does not send a crate back to the dock because a label is
missing — they write the best label they can, mark what still needs checking,
and bring it to the captain. Draft everything, label every inference, and let
the human instruct, adjust, and approve.

**Hard rules**

- Never create a ticket without explicit approval of the exact draft. Read-only
  tracker access until the human says yes.
- Draft, don't stall. If the seed leaves a section empty, write the best version
  you can from the code, docs, and tracker, and mark every inferred part
  `Proposed — confirm`. Never present an inferred file path, API name, config
  key, repro step, or provider behaviour as verified. The human reviews,
  adjusts, and approves; drafting is your job, not theirs.
- Ask only when a fact exists solely in the human's head — an observed error, a
  product decision, a private environment. Even then, propose a default in the
  same message and keep the draft moving; do not stop at a blank.
- Minimal and ready to execute. No motivational prose, no restating the title,
  no design document. The shortest body a fresh agent could pick up and run.
- Match the destination project, not a template. Read the project's own setup
  and a few of its existing tickets first; mirror its title style, body shape,
  tone, and type/label/priority conventions.
- One ticket per invocation unless the human asks for more. If the seed is
  really two outcomes, say so and ask whether to split.
- Do not move, edit, or create anything else in the tracker. Do not commit,
  push, or implement the ticket.

## Phase 1: Collect the seed (blocking)

Ask for the **title** and a **short description** of the ticket — one or two
sentences covering what it is and why it exists. Use plain text, one message.
If the invocation already supplied either, do not re-ask it. Keep any
destination, type, or lane hints from the invocation; Phase 2 uses them. Treat
anything the human says about scope, wording, or acceptance as a rule.

If the seed already reads like two outcomes, say so and ask whether to split
before drafting.

## Phase 2: Read the destination

Before drafting anything, learn where this ticket is going and how that place
writes tickets.

1. Resolve the project. If the invocation names a project, use it. Otherwise
   call `list_projects`, and if more than one could fit, ask once. Keep the
   project's `id`, `key`, and `ref`.
2. Call `get_project` for that project: columns, issue types, labels,
   assignees, and issue templates. These are the ids every later call needs.
   Never reuse an id from another project.
3. Call `list_cycles` and pick the active cycle (and any upcoming one) only if
   the human asked for a cycle or the project's convention is to file into the
   active cycle. Call `list_initiatives` only when a lane was named.
4. Read three to five existing issues of the same type or area with
   `list_issues` + `get_issue_by_number`. This is the project's backstore: learn
   how it actually writes titles, bodies, and acceptance criteria, and mirror
   that — do not impose this skill's sample structure where the project already
   has one. Note any real ticket link you find; Phase 5 reuses its pattern.
5. Do not ask the human anything the tracker can answer.

Then infer the issue type from the seed (spike/research, bug, feature, task,
tech debt), and the column, cycle, lane, labels, and priority from the
invocation and the project's conventions. Ask only what remains genuinely
ambiguous, in one message, and propose a default for each so drafting can
continue.

Now fill the gaps yourself. Read the code path, routes, tests, and docs behind
the seed, then draft each missing section:

- **For bugs** — reconstruct the reproduction from the real code path and
  existing tests. If the symptom itself only exists in the human's report,
  state the assumed symptom and propose the repro. Never fabricate the error
  text.
- **For spikes** — propose the decision the spike unblocks and two to five
  concrete options or unknowns from the code and docs.
- **For everything else** — draft the observable acceptance criteria from the
  described outcome and the project's conventions.

Anything inferred rather than verified goes in the draft as
`Proposed — confirm`, not as fact. If a detail can only come from the human —
a private environment, a product decision, an actual log — put it under
"Assumptions — confirm" and keep drafting. The draft must always be complete
enough to review; gaps are labelled assumptions, never invisible.

## Phase 3: Draft the ticket

Write the smallest body that a fresh agent could execute. Aim for roughly
5–15 lines for a normal ticket, 3–8 for a spike. Headings are optional; follow
what the destination project's existing tickets do.

**Spike / Research — minimal is correct**

- The question, in one sentence.
- Why now: the decision the answer unblocks.
- What to evaluate: two to five concrete options or unknowns.
- Exit: the deliverable (recommendation with sources, ADR, follow-up tickets).

No fake precision, no implementation plan.

**Bug — every item is mandatory**

- What happens now, and what should happen instead.
- Steps to reproduce — numbered, exact, starting from a known state.
- Where it lives — only file paths you have actually verified; omit the
  section if you cannot verify one, or mark an unverified guess
  `Proposed — confirm`.
- Acceptance criteria — a checklist, each item observable or testable.
- References — real tasks, ADRs, or docs only. No invented links.

**Feature / Task / Tech debt — description and AC are mandatory**

- Problem / why this exists.
- Scope: what changes, and what explicitly does not.
- Acceptance criteria — a checklist, each item observable or testable.
- References — real tasks, ADRs, or docs only.
- An optional "Where" section with verified paths.

Rules for every type:

- Title: one line, specific, in the project's own style. No "Fix:" or
  "Task:" prefixes unless the project already uses them.
- Acceptance criteria say what a person can observe or a test can assert —
  never "works correctly" or "is improved".
- Stay in scope: one outcome per ticket. Move adjacent ideas to "Out of scope"
  or offer a second ticket.
- Cite paths, APIs, and config keys only after checking them. Anything you
  could not check is written as `Proposed — confirm`, never as fact.

## Phase 4: Present the draft (blocking)

Show exactly what will be posted, including the resolved metadata:

```markdown
**Draft ticket — <project> / <type>**

**Title:** <title>
**Placement:** <cycle / lane / column> · <labels> · <priority>
**Assumptions to confirm:** <one line each, or "none">

---
<body exactly as it will be created>
---

Approve, edit, or cancel?
```

- **Approve** → go to Phase 5. Approval covers the assumptions listed; if one
  is wrong, say so and it becomes an edit.
- **Edit** → apply the changes, then show the complete draft again. A partial
  approval is not an approval. Instructions like "use this error message" or
  "drop that AC" are edits, not a restart.
- **Cancel** → stop. Nothing is created.

There is no waiting state: every gap is already drafted as an assumption, so
the human always has something concrete to correct. Never create first and
present afterwards "for confirmation".

## Phase 5: Create and hand back the link

On approval, create the issue with `create_issue`, using the ids resolved in
Phase 2 and the exact approved text. If the call fails, report the real error
and do not retry until the human says so.

Then present:

```markdown
Created **<KEY-N>** — <title>
<issue link>
Type: <type> · Cycle: <cycle or none> · Lane: <lane or none> · Column: <column>
```

Link rule:

- Resolve the tracker's web base once per session, in this order: a base or
  issue-link pattern the human supplies; a real ticket link found in the
  project's existing issues during Phase 2; the origin of the MCP server URL
  in the OpenCode config (for the `itsaplan` server, its `url`). Never
  hardcode an instance URL.
- The API does not return an issue URL and the SPA's route tree is not
  exposed to this skill, so do not invent a deep-link path. Use a pattern the
  human confirmed or one you extracted from a real existing-ticket link. If
  no pattern is known, ask once and remember it for the session; if the human
  has none, present the identifier with the tracker origin rather than a
  guessed link.
- Present the link as markdown: `[KEY-N](url)`.

## Closing behavior

End with the created identifier and link, then offer three choices: edit this
ticket, create another one, or stop. Editing an existing ticket follows the
same rule as creating one: show the exact change, get approval, then apply it.
Do not start the next ticket from the seed automatically — go back through
Phase 1.

## Out of scope

- Implementing, estimating, or designing the ticket's solution.
- Moving or editing unrelated tracker items.
- Creating a ticket from unlabelled guesses. Inferences are allowed only when
  marked `Proposed — confirm` and approved by the human.
