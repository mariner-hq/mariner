#!/usr/bin/env python3
"""ADR-012: every doc under docs/ must be reachable from docs/README.md."""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DOCS = ROOT / "docs"
INDEX = DOCS / "README.md"

LINK_RE = re.compile(r"\]\(([^)]+)\)")


def main() -> int:
    text = INDEX.read_text(encoding="utf-8")
    links: set[str] = set()
    for target in LINK_RE.findall(text):
        target = target.split("#", 1)[0].strip()
        if not target or target.startswith(("http://", "https://", "mailto:")):
            continue
        links.add(target.lstrip("./"))

    missing: list[str] = []
    for path in sorted(DOCS.rglob("*.md")):
        if path == INDEX:
            continue
        rel = path.relative_to(DOCS).as_posix()
        # docs/plans/ is gitignored local scratch, never published.
        if rel == "plans" or rel.startswith("plans/"):
            continue
        covered = rel in links
        if not covered:
            # A directory link covers everything below it.
            parts = rel.split("/")[:-1]
            covered = any("/".join(parts[: i + 1]) + "/" in links for i in range(len(parts)))
        if not covered:
            missing.append(rel)

    if missing:
        for rel in missing:
            print(f"ERROR: docs/{rel} is not linked from docs/README.md", file=sys.stderr)
        return 1
    print("OK - every doc is reachable from docs/README.md")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
