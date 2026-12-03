#!/usr/bin/env python3
"""Reject in-code comments that cite identifiers a reader cannot resolve.

ADR-012: comments explain intent and tradeoffs; they do not point at task,
issue, or plan identifiers. The task queue is `.agents/tasks/` and the ADRs are
`.agents/decisions/`; the phase plans live in a gitignored directory, so an
`Issue 19`, `WI-5`, `R3c`, `P15` or `A3b` in a comment is dangling for every
reader of the repository.

Why this is a separate script rather than one grep: the `S` family collides
with legitimate season tokens (`S1`, `S01E01`, `"s1"`), which the naming
parser and its tests discuss constantly. Those are exempt; `S`-family plan
ids are still covered by the ADR-012 policy, just not by this guard. `P` is
limited to one or two digits so pixel formats (`P010`, `P210`) do not trip it,
and `C0` (the control-character block) is exempt for the same reason.

Usage:
    scripts/adr/plan-id-scan.py            # check, exit 1 on hits
    scripts/adr/plan-id-scan.py --list     # list hits, exit 0
    scripts/adr/plan-id-scan.py --selftest # prove the matcher's exemptions

Only comment lines are scanned: Rust `//`, `///`, `//!`, `/*`, `*`; TS `//`,
`/*`, `*`, and JSX `{/*`.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOTS = ("crates", "web/src")
SKIP_SUFFIXES = (".rs", ".ts", ".tsx")
SKIP_PARTS = ("target", "node_modules", "dist")
SKIP_FILES = ("types/api.ts",)

# Unresolvable plan/task identifiers. `\b` keeps `AV1`, `VP9`, `H.264`,
# `yuv420p10le` and `S01E01` out of the match.
PLAN_ID = re.compile(
    r"\b(?:Issue\s+\d+|WI-\d+|R\d+[a-z]?|P\d{1,2}[a-z]?|[ATOC]\d{1,2}[a-z]?)\b"
)

# Tokens that look like a plan id but are domain vocabulary.
ALLOWED = {
    "C0",  # C0 control characters (U+0000-U+001F), not a plan item
}

COMMENT_PREFIXES = ("//", "/*", "*", "{/*")


def hits_in_line(line: str) -> list[str]:
    stripped = line.lstrip()
    if not stripped.startswith(COMMENT_PREFIXES):
        return []
    return [m.group(0) for m in PLAN_ID.finditer(line) if m.group(0) not in ALLOWED]


def scan() -> list[tuple[str, int, str, str]]:
    found: list[tuple[str, int, str, str]] = []
    for root in ROOTS:
        base = Path(root)
        if not base.exists():
            continue
        for path in base.rglob("*"):
            if not path.is_file() or path.suffix not in SKIP_SUFFIXES:
                continue
            if any(part in path.parts for part in SKIP_PARTS):
                continue
            if any(str(path).endswith(skip) for skip in SKIP_FILES):
                continue
            for number, line in enumerate(
                path.read_text(encoding="utf-8", errors="ignore").splitlines(), 1
            ):
                for token in hits_in_line(line):
                    found.append((str(path), number, token, line.strip()))
    return found


def selftest() -> int:
    cases = {
        "// AV1 and VP9 direct-play; H.264 remuxes via yuv420p10le/P010": [],
        "// a C0 control character is never a filename": [],
        '// scene convention: "S01.E01", "S01-E01", "s1"': [],
        "// R3c shares the producer across clients": ["R3c"],
        "// Issue 19: the GPU ladder shape": ["Issue 19"],
        "// WI-5 pause watchdog": ["WI-5"],
        "// P15 retry budget (P7.7)": ["P15", "P7"],
        "// A3b returns the remaining gaps": ["A3b"],
        "// O1 exposes Prometheus metrics": ["O1"],
        "// C1 is the decided client strategy": ["C1"],
    }
    failures = 0
    for line, expected in cases.items():
        got = hits_in_line(line)
        if got != expected:
            failures += 1
            print(f"FAIL selftest: {line!r} -> {got}, expected {expected}")
    if failures:
        return 1
    print(f"OK - plan-id matcher selftest ({len(cases)} cases)")
    return 0


def main(argv: list[str]) -> int:
    if "--selftest" in argv:
        return selftest()
    found = scan()
    listing = "--list" in argv
    for path, number, token, line in found:
        print(f"{path}:{number}: {token}: {line[:140]}")
    if listing:
        return 0
    if found:
        print(
            f"\n{len(found)} dangling plan/task identifier(s) in comments.",
            "Rewrite the meaning in words, or delete the comment (ADR-012).",
            file=sys.stderr,
        )
        return 1
    print("OK - no dangling plan/task identifiers in code comments")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
