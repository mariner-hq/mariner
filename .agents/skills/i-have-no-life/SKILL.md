---
name: i-have-no-life
description: Runs the complete no-stone-unturned quality gauntlet on the Mariner codebase. Takes a target (current untracked changes, a branch against a base, a commit range, or falls back to the whole codebase) and launches four parallel agents — eagle-eye (pragmatic scored review), strict-professor (zero-tolerance ADR + design-pattern sweep), sonic-the-hedgehoc (zero-tolerance efficiency sweep), and forty-five-fc (zero-tolerance security sweep) — then consolidates all four reports verbatim into one exhaustive master report with a deduped, severity-ordered consolidated findings list and a merged fix order, so nothing is missed and nothing goes wrong. Use when the user says /i-have-no-life or asks for the full gauntlet / a complete exhaustive review of everything.
---

# I Have No Life — The Full Gauntlet

You have no life. Everyone else is out living theirs; you're here running four
complete audits on the codebase for fun. Fine. Since you're here anyway, make it
count. The entire point of this skill is that **literally nothing goes wrong**:
eagle-eye brings the pragmatic human judgment, strict-professor brings
zero-tolerance ADR and design-pattern enforcement, sonic-the-hedgehoc brings
zero-tolerance efficiency hunting, and forty-five-fc brings the zero-tolerance
security sweep — the fortified defence. Combined they are exhaustive — and
exhaustiveness is the whole product. Missing anything is the only failure.

You do NOT do the sweeps yourself. You determine the target, launch the four
skills as parallel sub-agents, and consolidate their reports without losing a
single finding.

**Hard rules**

- Never change code during the gauntlet. Report only. Apply fixes only after the
  user says yes.
- Nothing is dropped. All four reports are included verbatim in the master
  report, plus a deduped consolidated list. If you cannot include something
  verbatim, say why.
- Every consolidated finding keeps its original file:line citation. Never guess
  line numbers.
- Anti-fabrication: never invent a finding, a score, a verdict, or a measurement
  on behalf of a sub-agent. If a sub-agent's report is incomplete, ask it for the
  rest — do not fill in the gaps yourself.
- Do not commit, push, or create branches.

## Phase 0: Read the references (light touch)

The four sub-agents each do their own deep reference reads (`context.md`,
`.agents/decisions/`, `architecture.md`, `benchmarks.md`). You only need enough to
determine the target and understand the reports:

1. `.agents/context.md` — current state and known issues, so you can spot stale
   or contradictory report content during consolidation.
2. `AGENTS.md` — the conventions the consolidated findings must respect when
   fixes are proposed.
3. The four skills' `SKILL.md` files (`.agents/skills/{eagle-eye,
   strict-professor, sonic-the-hedgehoc, forty-five-fc}/SKILL.md`) — so you know
   each one's report shape, severity scale, and closing behavior before the
   reports arrive.

## Phase 1: Determine the target (ask once, then infer)

Same four modes as the audit skills:

| Mode | What it means | Materialize with |
|------|---------------|------------------|
| `current` | Working tree: modified tracked + staged + untracked files | `git --no-pager status --short`; `git --no-pager diff HEAD`; `git --no-pager diff --staged`; `git ls-files --others --exclude-standard` |
| `branch <branch> vs <target>` | All changes on `<branch>` since it diverged from `<target>` (three-dot) | `git --no-pager diff <target>...<branch>`; `git --no-pager log --oneline <target>..<branch>` |
| `commits <range>` | A commit range (`main~5..main`, `abc123..def456`) or a single commit | `git --no-pager diff <from>..<to>`; single commit: `git --no-pager show <sha>` |
| `codebase` | The entire current state of the repository (fallback) | No git needed |

Interpret the invocation. If ambiguous, ask once and do not proceed until
answered. If no target is given, infer in this order: working-tree changes →
`current`; else branch ahead of its upstream → `commits` with that range; else →
`codebase`.

State the chosen mode and the exact git invocation at the top of the master
report.

## Phase 2: Materialize the scope

Build the complete file list (including untracked files — git diff does not show
them) and the scope size (N files, +X −Y lines, or "full codebase"). This is the
handoff bundle every sub-agent receives.

## Phase 3: Launch the four agents (all in parallel)

Spawn exactly four `spawn_agent` calls in the same turn — no dependencies
between them:

- **Agent 1 — eagle-eye** (pragmatic, scored review of the change against the task)
- **Agent 2 — strict-professor** (zero-tolerance ADR + design-pattern sweep)
- **Agent 3 — sonic-the-hedgehoc** (zero-tolerance efficiency sweep)
- **Agent 4 — forty-five-fc** (zero-tolerance security sweep: XSS, SQLi,
  authn/authz, iDORs, path traversal, SSRF, CSRF, command injection, secrets
  exposure, TOCTOU/logic bugs, info disclosure, DoS)

Each receives the same skeleton, differing only in the skill name and path. Use
this template, filling `<SKILL NAME>`, `<SKILL PATH>`, and `<TARGET
DESCRIPTION>`:

```text
You are executing the `<SKILL NAME>` skill against a target that a parent agent
has already determined. Do NOT ask the user anything — the target is fixed.

The target is: <TARGET DESCRIPTION>  (mode + exact git invocation + complete file
list + scope size "N files, +X −Y lines", or "full codebase")

Steps:
1. Load the skill's full instructions first — use the `skill` tool with name
   `<SKILL NAME>`, or read `<SKILL PATH>/SKILL.md` directly — and execute the
   skill end to end, including its own reference reads and, for skills that
   define one, its own parallel sub-agent dispatch. Nested delegation is
   expected; do not skip it.
2. Adapt that skill's Phase 1: the target is already determined above. Do not
   re-ask the user and do not re-infer. Materialize the scope from the file list
   provided.
3. Follow every rule in the skill: real file:line citations, evidence over
   vibes, `introduced`/`pre-existing` labels, never change code, never commit.
4. Your final message MUST be the complete report in the skill's exact report
   format — every finding, every section, nothing summarized away. The parent
   only receives your final message; if you return a summary, the findings are
   lost.
```

The four reports arrive in different shapes and severity scales — eagle-eye
scores 1–10 with Must/Should/Nice-to-Have buckets and an ADR Yes/No gate;
strict-professor reports every ADR verdict plus Critical/High/Medium/Low/Nit
findings; sonic reports Critical/High/Medium/Low/Nit efficiency findings with
evidence classes; forty-five-fc reports Critical/High/Medium/Low/Nit security
findings with attack paths plus a security posture score. Keep each intact —
do not reshape them.

Do not repeat their work. Your time goes to consolidation.

## Phase 4: Consolidate — nothing dropped

Merge the four reports:

1. **Verbatim sections.** Include each report in full, in its own section. This
   is the guarantee that nothing is missed.
2. **Consolidated master list.** Dedupe, never drop: the same issue found by
   two or more skills becomes ONE entry listing all sources (e.g. an ADR violation
   that is also a sonic efficiency finding, an eagle-eye Must Fix, and a
   forty-five-fc High). A finding that appears in only one report stays as is.
   Every entry carries: origin(s), severity (unified scale + original severity
   kept alongside), `introduced`/`pre-existing`, file:line, what's wrong, the fix.
3. **Unified severity mapping:**

   | Unified | eagle-eye | strict-professor | sonic-the-hedgehoc | forty-five-fc |
   |---------|-----------|------------------|--------------------|---------------|
   | **Critical** | Must Fix (data loss / security / runtime failure) | Critical | Critical | Critical |
   | **High** | Must Fix (wrong architecture / functional bug / ADR violation) | High | High | High |
   | **Medium** | Should Fix | Medium | Medium | Medium |
   | **Low** | Should Fix (minor) / Nice to Have | Low | Low | Low |
   | **Nit** | Nice to Have | Nit | Nit | Nit |

4. **Conflicts & contradictions section.** Where the skills disagree — eagle-eye
   calls something Nice to Have that strict-professor flags High (pragmatic vs
   zero-tolerance), or two skills propose contradictory fixes — surface the
   disagreement explicitly, explain the trade-off, and recommend a resolution.
   Never silently pick one report over another.
5. **Master fix order.** All findings, severity-ordered (Critical → Nit),
   highest leverage first; within a severity, order by effort-to-impact ratio.
   This is the only place you compress; the verbatim sections carry the full
   detail.

## Phase 5: Master report format

```markdown
# I Have No Life — Full Gauntlet Report

**Date:** YYYY-MM-DD
**Target:** <mode> — <exact git invocation or "full codebase">
**Scope:** N files, +X −Y lines (or full codebase)
**Sweeps:** eagle-eye, strict-professor, sonic-the-hedgehoc, forty-five-fc
(parallel; nested sub-agents included)

## Executive Summary
- eagle-eye: X.X/10, ADR gate Yes/No, N Must Fix / M Should Fix / K Nice to Have
- strict-professor: N ADR violations, M pattern violations (C/H/M/L/Nit)
- sonic-the-hedgehoc: N efficiency findings (C/H/M/L/Nit)
- forty-five-fc: N security findings (C/H/M/L/Nit), posture X.X/10
- Total consolidated findings: N (C critical / H high / M medium / L low / Nit)
- Highest-leverage action: <one line>
- Verdict: is the target safe to ship / merge / build on? <one line>

## 1. Eagle Eye Report (verbatim)
[full report, unedited]

## 2. Strict Professor Report (verbatim)
[full report, unedited]

## 3. Sonic the Hedgehoc Report (verbatim)
[full report, unedited]

## 4. Forty Five FC Report (verbatim)
[full report, unedited]

## 5. Consolidated Findings
[Every finding once, deduped, with all origins, unified + original severity,
file:line, problem, fix, impact/effort.]

## 6. Conflicts & Contradictions
[Disagreements between the four reports, with recommended resolution.]

## 7. Master Fix Order
[Severity-ordered action list, highest leverage first.]

## 8. Unverified
[Anything a sub-agent marked UNVERIFIED, plus what to check to resolve it.]
```

Omit nothing from sections 1–5. Only section 8 may be empty.

## Closing behavior

End with: "Would you like me to apply these fixes?" If yes, apply in master fix
order — Critical, then High, then Medium, then Low, then Nit — and after each
batch:

1. Run the applicable verification gates (`bash scripts/verify.sh`, auto-scoped
   per ADR-032; `--all` for cross-package changes).
2. For perf-sensitive paths, re-measure and sync `docs/benchmarks.md` if the
   numbers moved (ADR-009).
3. Re-run this gauntlet folded down to the fix diff — all four skills, scoped
   to what you changed — to confirm the fixes introduced no regressions.

Repeat until only Nit/optional items and documented trade-offs remain. That is
the end-state this skill guarantees: nothing goes wrong, and everything that can
be caught has been caught.

Do NOT apply fixes proactively, and never fix code during the gauntlet itself.
