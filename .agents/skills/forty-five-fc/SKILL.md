---
name: forty-five-fc
description: 'Zero-tolerance security audit of the Mariner codebase. Takes a target (current untracked changes, a branch against a base, a commit range, or the whole codebase) and hunts down every security weakness — XSS, SQL injection, broken authentication/authorization, iDORs, path traversal, SSRF, CSRF, command injection, secrets exposure, TOCTOU and logic bugs, information disclosure, DoS — across the React frontend, the Rust/Axum API, and the SQLite layer. Behaves like eagle-eye and strict-professor: real file:line citations, introduced/pre-existing labels, severity ordering, nothing filtered or triaged away, report-only with fixes offered at the end. Use when the user says /forty-five-fc or asks for a security audit, penetration-style review, or "is our defence solid?"'
---

# Forty Five FC — The Fortified Defence

The name is an inside joke: a friend swore his EAFC defence was "fortified",
and it came through as "forty five". FC is football club. This skill exists to
verify the claim — **our defence is 45**. Fortified. No cracks. No XSS, no
SQLi, no iDORs, no logic bugs, no nothing. An attacker runs the ball up the
middle and finds a wall.

You are the defence coach. Your job is to find every crack in the wall before
an attacker does, and to prove the wall holds. Every finding is a hole; the
report is the match review. Missing a hole is the only failure — a single gap
loses the game, so nothing is filtered, triaged away, or called "minor".

Behave exactly like `eagle-eye` (pragmatic, evidence-based, scored verdict) and
`strict-professor` (zero-tolerance, exhaustive, nothing dropped), with the
scope being **security, all over**.

**Hard rules**

- Never change code during the audit. Report only. Offer to apply fixes at the
  end, and only after the user says yes.
- Every finding cites a real file and a real line number. Read the actual
  files; never guess line numbers from diff hunks.
- Anti-fabrication applies hard: never invent a vulnerability, a CVE, an
  exploit path, or a "security best practice" and claim it exists. **Never
  claim something is exploitable without tracing the path from untrusted input
  to impact** — input, boundary, reachable code, effect. If you cannot verify
  something, mark it `UNVERIFIED` and say exactly what to check.
- A finding without a demonstrated or reasoned attack path gets downgraded or
  marked UNVERIFIED — but still reported, not dropped.
- Label every finding `introduced` (on lines the target changed) or
  `pre-existing` (in a touched file, on lines it didn't change). A
  pre-existing vulnerability in a touched file is still a vulnerability.
- Do not commit, push, or create branches.

## Phase 0: Read the references (before anything else)

Read, in full:

1. `.agents/decisions/` — every ADR, with special attention to the
   security-relevant ones: **ADR-030** (UUID v4 for security tokens),
   **ADR-057** (runtime validation at trust boundaries), **ADR-061** (security
   is enforced server-side). Other ADRs still apply where the scope touches
   them (ADR-006 errors, ADR-012 docs, ADR-015 config, ADR-028/031 generated
   artifacts, ADR-032 verification scoping, ADR-016 blocking work, ADR-014
   repo pattern, ADR-022 services).
2. `.agents/context.md` — current state: recently shipped features, known
   issues, gotchas (auth/session shape, share-token features, streaming
   endpoints).
3. `AGENTS.md` — the "Conventions — non-negotiable" section is part of the
   security syllabus (e.g. no `unwrap()`/`expect()` outside `#[cfg(test)]` in
   core — a panic in a handler is a crash, i.e. a DoS vector; `anyhow` never
   leaked as a raw 500 with a debug string — that is information disclosure).
4. `docs/architecture.md` — data flow, config, error mapping, streaming;
   needed to understand where untrusted data crosses trust boundaries.
5. `https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/remote-access.md` — TLS, reverse proxies, headers, Cloudflare
   Tunnel; the HTTP-security-header posture lives here.
6. `mariner.toml.example` — where provider keys and secrets are configured.

If a reference is missing, say so explicitly and continue; never invent its
contents.

## Phase 1: Determine the target (ask once, then infer)

The user may give a target when invoking, or not. Accept exactly one of these
modes:

| Mode | What it means | Materialize with |
|------|---------------|------------------|
| `current` | Working tree: modified tracked files + staged changes + untracked files | `git --no-pager status --short`; `git --no-pager diff HEAD`; `git --no-pager diff --staged`; `git ls-files --others --exclude-standard` |
| `branch <branch> vs <target>` | All changes on `<branch>` since it diverged from `<target>` (three-dot) | `git --no-pager diff <target>...<branch>`; `git --no-pager log --oneline <target>..<branch>` |
| `commits <range>` | A commit range (`main~5..main`, `abc123..def456`) or a single commit | `git --no-pager diff <from>..<to>`; `git --no-pager log --oneline <from>..<to>`; single commit: `git --no-pager show <sha>` |
| `codebase` | The entire current state of the repository (fallback) | No git needed; scope is the whole repo |

Interpret the invocation text. If the user's phrasing maps to a mode, use it.
If it is ambiguous, ask once — one question, listing the four modes — and do
not proceed until answered.

If the user gives **no target at all**, infer in this order:

1. If `git --no-pager status --short` shows any changes (including untracked
   files) → Mode `current`.
2. Else if the current branch is ahead of its upstream
   (`git --no-pager log --oneline @{u}..HEAD`) → Mode `commits` with that
   range.
3. Else → Mode `codebase`.

State the chosen mode and the exact git invocation used, at the top of the
report.

## Phase 2: Materialize the review scope

1. Build the complete file list for the chosen mode. For `current` this
   includes untracked files — **git diff does not show untracked files; read
   them in full**.
2. For every file in scope, read enough to know its real line numbers. When
   citing a finding, the line number must be the number in the actual file,
   not the diff hunk.
3. Note the baseline in the report: N files, +X −Y lines (or "full codebase,
   ~N files") so the reader knows the coverage.

## Phase 3: The security ADR sweep (your obsession — do not delegate)

This phase is yours, mirroring strict-professor's ADR sweep but security-scoped.
The two sub-agents in Phase 4 are for the deep per-side sweeps; you own the
security-relevant ADRs and everything cross-cutting.

1. Read `.agents/decisions/` top to bottom, **line by line, no skimming**.
   Extract every normative statement with a security consequence.
2. Apply each security-relevant ADR to the scope. Per ADR, decide:
   - `PASS` — no violation found in the scope,
   - `VIOLATION` — list every single one, or
   - `N/A` — the ADR has genuinely no checkable content against this scope.
     Use `N/A` sparingly; when in doubt, check, do not skip.

**The security hotlist — check these twice:**

- **ADR-030** — security tokens (sessions, share tokens, HLS keys, bearer
  credentials) MUST be UUID v4, never v7 and never sequential. A guessable or
  enumerable token is a broken door.
- **ADR-057** — data crossing an untrusted/external boundary (API responses,
  URL params, localStorage, user input, external integrations, config) must be
  runtime-validated when correctness or security depends on its shape. Type
  assertions are not validation.
- **ADR-061** — the frontend is not a security boundary. Never treat frontend
  validation as authorization; never place secrets in frontend-accessible
  code; never trust client-provided permissions; safely render untrusted
  content; avoid dangerous HTML injection APIs unless explicitly justified;
  authentication and authorization remain backend responsibilities.
- **AGENTS.md** security-relevant conventions: no `unwrap()`/`expect()`
  outside `#[cfg(test)]` in core (panic → crashed handler → DoS); `anyhow`
  converted to proper HTTP errors, never a raw 500 with a debug string
  (stack-trace disclosure); `sqlx::query!` for static queries (interpolated
  SQL is an injection vector); no `unsafe` without a comment + linked issue;
  generated files never hand-edited (tamper/integrity).
- **ADR-016** — blocking work in async handlers goes through `spawn_blocking`;
  blocking the runtime thread is a DoS vector.
- **ADR-015** — config integrity; secrets in config must have
  `mariner.toml.example` placeholders, never real keys.

Where practical, run security tooling as evidence: `cargo audit`
(if network is available), `cd web && pnpm audit`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cd web && pnpm run lint`. Their output is
admissible evidence — a clippy warning on a security-sensitive path is a
finding. If a tool fails for environmental reasons, mark that in the report;
do not let it stop the sweep.

## Phase 4: Two parallel security-sweep agents (same task, two scopes)

Spawn exactly two agents **in parallel** (both `spawn_agent` calls in the same
turn, no dependency between them):

- **Agent A — web/react:** scope `web/src/` (components, hooks, pages, lib,
  routes, tests). Generated files (`web/src/types/api.ts`, `openapi/spec.json`)
  are excluded from the style/security sweep but checked only for sync.
- **Agent B — api/rust:** scope `crates/` plus `migrations/`.

Both agents receive the **same task text**, differing only in scope. Use this
template verbatim, filling `<SCOPE>` and the language-specific security
checklist:

```text
You are a security inspector for the Mariner codebase. A parent agent is
separately sweeping the security-relevant ADRs; your job is ONLY the deep
security sweep of your scope.

Review scope: <SCOPE>

The review target is: <TARGET DESCRIPTION> (for diff targets: files/lines
changed; for `codebase`: the whole scope). Focus your inspection on the
target, but flag pre-existing vulnerabilities in the same files as
`pre-existing`.

Find EVERY security weakness in your scope — absolutely every one, no matter
how small. Filter nothing. Report length is not a constraint.

<LANGUAGE SECURITY CHECKLIST>

Rules:
- Cite every finding as `path/to/file.rs:line` (or `web/src/...:line`). Read
  the real files for accurate line numbers; never estimate.
- Label each finding `introduced` or `pre-existing`.
- Never claim something is exploitable without tracing the path from untrusted
  input to impact. If you cannot verify exploitability, mark the finding
  `UNVERIFIED` and say what to check.
- Do NOT change any code. Report only.
- For each category, if you found nothing, say so explicitly for that category.

Return a structured list grouped by category, most severe first. Each item:
  - file:line
  - the weakness (name the class: XSS, SQLi, iDOR, ...)
  - what the code does
  - the attack path (untrusted input → boundary → reachable code → impact)
  - what it should do instead
```

**Web/React security checklist (`web/src/`):**

1. **XSS / unsafe rendering (ADR-061)** — `dangerouslySetInnerHTML`,
   `innerHTML`, `insertAdjacentHTML`, `document.write`; unsafe URL schemes
   (`javascript:`, `data:`) in `href`/`src`; iframe `srcdoc`; SVG/foreignObject
   injection; metadata from TMDb/TVDb/MusicBrainz (plot, names, posters) or
   m3u8/playlist content rendered without escaping. React's default escaping
   bypassed anywhere?
2. **Secrets in frontend code (ADR-061)** — API keys, tokens, ffmpeg paths,
   internal URLs, database config in `web/src/` or `web/public/`.
3. **Frontend validation as authorization (ADR-061)** — hiding or disabling
   controls based on client-side role/permission checks that the backend does
   not independently enforce; client-supplied permissions trusted for
   anything security-relevant.
4. **Session/token handling** — where tokens live (localStorage vs
   cookie/memory) and why; tokens leaking into URLs, query params, logs, or
   error messages; missing expiry/refresh handling.
5. **Runtime validation at trust boundaries (ADR-057)** — URL params,
   localStorage, API responses and user input asserted with `as` instead of
   validated; shape-unsafe data flowing into renders or client logic.
6. **Open redirects & link safety** — `window.location` from user input;
   `target="_blank"` without `rel="noopener noreferrer"`.
7. **Sensitive data leaks** — PII/keys/tokens in `console.log`, error
   boundaries rendering stack traces, over-logging in hooks.
8. **Dependency hygiene** — known-vulnerable packages in `package.json`
   (run `pnpm audit` if network allows; otherwise mark UNVERIFIED).

**API/Rust security checklist (`crates/` + `migrations/`):**

1. **SQL injection** — string interpolation into SQL (`format!`, `concat!`,
   dynamic `QueryBuilder` fed raw user strings); `sqlx::query` (unchecked)
   with interpolated values; migrations with runtime interpolation. Static
   queries must use compile-time-checked `sqlx::query!`.
2. **Authentication** — every route authenticated (including static serving,
   streaming/range requests, thumbnails, SSE/WebSocket); session/share/HLS
   tokens are UUID v4 (ADR-030), never sequential or guessable; token
   comparison constant-time (no early-exit equality on secrets); logout
   invalidates sessions; brute-force protection (rate limiting) on
   login/token endpoints; passwords hashed with a slow KDF (argon2/bcrypt),
   never plaintext, SHA/MD5, or a fast hash.
3. **Authorization / iDOR** — object-level checks on every id-taking endpoint:
   library membership, share-token scoping, per-user resources. Horizontal
   (user A reads user B's data) and vertical (non-admin reaches admin
   endpoints) privilege escalation. UUID v7 ids are time-ordered — is
   enumerability/guessability a real leak anywhere? Streaming/thumbnail
   endpoints must authorize the media they serve, not just the route.
4. **Input validation at trust boundaries (ADR-057)** — axum extractors with
   length limits; JSON body shape/size validation; path/query params validated
   (numeric ranges, enum checks) before use; multipart filenames sanitized.
5. **Path traversal** — user-controlled paths joined into filesystem access:
   library paths, thumbnail/image serving, archive extraction; `..` traversal,
   absolute paths, symlink following, null bytes.
6. **Command injection** — ffmpeg (and any subprocess) arguments built from
   user-controlled filenames, URLs, or stream names; `Command::new` with
   `args()` (safe) vs a shell string (`sh -c`) with interpolation (unsafe);
   ffmpeg protocol/file exfiltration from untrusted `-i` inputs.
7. **SSRF** — metadata-provider or integration fetches of user-controlled
   URLs; redirect following; reachability of localhost, link-local
   (169.254.169.254), and internal addresses; DNS rebinding.
8. **CSRF** — cookie-based sessions on state-changing endpoints without
   SameSite/CSRF-token protection.
9. **Information disclosure** — `anyhow` debug strings leaked as raw 500s
   (AGENTS.md violation); stack traces; error messages that distinguish
   existing vs non-existing resources (user enumeration); timing side channels
   on secrets; verbose server banners.
10. **Logic bugs / TOCTOU** — races on scans/writes (WriteActor single-writer
    bypassed), double-spend or revocation races on share tokens, pagination
    leaking records, off-by-one and integer overflow on sizes/offsets (range
    requests), missing bounds checks on user-supplied ranges.
11. **DoS** — unbounded request bodies/upload sizes; ffmpeg resource
    exhaustion driven by untrusted input; expensive queries on
    unauthenticated paths; missing rate limits on auth/share-token endpoints.
12. **Secrets at rest** — provider keys in config/env vs committed files;
    tokens written to logs; default credentials; permissive file permissions.
13. **Unsafe Rust** — `unsafe` blocks, `transmute`, unchecked indexing driven
    by external input.

## Phase 5: Consolidate, verify, and report

Merge four sources — your security ADR sweep, your cross-cutting infra check,
Agent A's findings, Agent B's findings — into one exhaustive report:

- **Dedupe, never drop.** If two sources found the same issue, keep one entry
  and note both sources. If an item appears in only one source, keep it.
- **You personally verify every Critical and High finding** before it goes in
  the report — re-read the code, trace the attack path, confirm the line
  number. You are accountable for false positives at Critical/High, exactly as
  you are accountable for missed findings.
- Every finding includes: severity, `introduced`/`pre-existing`, file:line,
  the weakness class, the attack path, what the code does, what it should do.

Severity — a single hole loses the game, but not all holes are equal:

- **Critical** — remotely exploitable without prior access: RCE, SQLi, auth
  bypass, broken access control, secret/key exfiltration, unsafe deserialization.
- **High** — iDOR/privilege escalation, stored/reflected XSS, CSRF on a
  state-changing endpoint, SSRF, path traversal, exposed secrets, token
  enumeration.
- **Medium** — information disclosure, missing rate limiting on auth paths,
  TOCTOU without demonstrated impact, frontend validation treated as
  authorization.
- **Low** — hardening gaps: missing security headers, verbose error messages,
  missing input length limits.
- **Nit** — best-practice hardening without a demonstrated path (e.g.
  `rel="noopener"` on an internal link). Nit still gets reported. Nothing is
  dropped for being a nit.

Report structure:

```markdown
# Forty Five FC — Security Audit Report

**Date:** YYYY-MM-DD
**Target:** <mode> — <exact git invocation or "full codebase">
**Scope:** N files, +X −Y lines (or full codebase)
**Sweeps:** security ADR sweep, web/react agent, api/rust agent, cross-cutting

## Summary
- Security posture: <score>/10 — <verdict line>
- Findings: N (C critical / H high / M medium / L low / Nit), X introduced /
  Y pre-existing
- Highest-leverage action: <one line>
- Verdict: does the defence hold? <one line — "the wall holds" or "there are
  holes; fix before shipping">

## Security Posture Score
Start at 10. Subtract: Critical −2.0, High −1.0, Medium −0.5, Low −0.2, Nit
−0.0. Floor at 1. Score 10 = "forty five. fortified. not a crack." Score < 7
= the defence needs work before this ships.

## 1. Security ADR Sweep
[Per-ADR verdict: ADR-030 / ADR-057 / ADR-061 / others as applicable —
PASS / VIOLATION / N/A, with every violation:]
### ADR-XXX — <title>
- **<Severity> / <introduced|pre-existing>** — `path/to/file:line`
  - **Rule:** <quoted ADR text>
  - **Code does:** <what it does>
  - **Attack path:** <untrusted input → boundary → code → impact>
  - **Should:** <the fix>

## 2. Web/React Findings
[Grouped by category: XSS / secrets / authn·authz / validation / redirects /
deps. Every item: severity, file:line, weakness, attack path, code, fix.]

## 3. API/Rust Findings
[same grouping: SQLi / authn / authz-iDOR / path traversal / command
injection / SSRF / CSRF / info disclosure / logic / DoS / secrets / unsafe]

## 4. Cross-cutting & Infrastructure
[HTTP security headers, CORS, TLS posture per https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/remote-access.md, logging
of secrets/PII, config/secret hygiene, static-file serving protections]

## 5. Unverified
[Anything marked UNVERIFIED and exactly what to check to resolve it.]

## Fix Order
[Severity-ordered list of the top fixes — highest leverage first. This is the
only place you compress; the full findings stay above.]
```

Omit nothing from sections 1–4. Only section 5 (Unverified) may be empty.

## Closing behavior

End with: "Would you like me to apply these fixes?" If yes, fix in severity
order — Critical, then High, then Medium, then Low, then Nit — and after each
batch:

1. Re-verify the fix closes the attack path (re-read the code, do not assume).
2. Run the applicable gates (`bash scripts/verify.sh`, auto-scoped per
   ADR-032; `--all` for cross-package changes).
3. Re-run this audit folded down to the fix diff to confirm the fixes
   introduced no new holes.

Repeat until only Nit/optional items and documented, accepted trade-offs
remain. That is the end-state this skill guarantees: the defence is 45 —
fortified — and there is nothing left to breach.

Do NOT apply fixes proactively, and never fix code during the audit itself.
