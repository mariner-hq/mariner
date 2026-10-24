# ADR tooling

Every architecture decision is one file in `.agents/decisions/` with YAML
front-matter and a `## Rule` / `## Enforcement` body. The index
(`.agents/decisions/README.md`) is generated — never edit it by hand.

## Add an ADR

1. Copy `.agents/decisions/_TEMPLATE.md` to `NNN-kebab-title.md`.
2. Fill the front-matter:
   - `id` — the three-digit number (must match the filename).
   - `title` — must match the `# ADR-NNN: <title>` heading exactly.
   - `status` — `accepted`, `amended`, `superseded`, or `deprecated`.
   - `area` — `backend`, `api`, `frontend`, `process`, `docs`, or `release`.
   - `date` — `YYYY-MM-DD`.
   - `enforced_by` — one or more paths that exist: an executable guard under
     `scripts/adr/guards/` or a test file. A rule with no mechanical check is
     still an ADR, but it must be `status: policy` with an empty
     `enforced_by`.
3. Write the rule as imperative, testable statements. Keep the file under
   90 lines; move rationale and examples to the doc that owns them.
4. Add the guard (`scripts/adr/guards/adr-NNN.sh`) that proves the rule, or
   point `enforced_by` at the test file that does. Do not add a placeholder
   guard that only checks a file exists.
5. Regenerate the index and check:

   ```bash
   python3 scripts/adr/adr.py index --write
   python3 scripts/adr/adr.py check
   bash scripts/adr/run-guards.sh
   ```

## Commands

```bash
python3 scripts/adr/adr.py check           # format + index + enforcement registry
python3 scripts/adr/adr.py index --write   # regenerate README.md
python3 scripts/adr/adr.py guards          # list the unique gate scripts
bash scripts/adr/run-guards.sh             # run every ADR guard
```

## Registers that require an entry

- `scripts/adr/rust-deps.txt` — every `[workspace.dependencies]` entry, with
  a reason (ADR-062).
- `scripts/adr/web-deps.txt` — every `web/package.json` dependency, with a
  reason (ADR-062).
- `scripts/adr/cascade-allowlist.txt` — every `table.column` that uses
  `ON DELETE CASCADE` (ADR-074).
- `scripts/adr/module-size-allowlist.txt` — existing modules over the ~1,000
  non-test-line trigger (ADR-075). New offenders fail; remove the entry when
  the file drops below the trigger.
- Policy ADRs: `status: policy` and `enforced_by: []`. They are binding
  judgment rules, reviewed rather than CI-gated. Any other status must name a
  real gate.
