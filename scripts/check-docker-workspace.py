#!/usr/bin/env python3
"""Keep the Docker manifest-cache stage in sync with the Cargo workspace.

The builder copies member manifests (and creates dummy target files) before
`cargo fetch`, so an unchanged dependency layer can be cached. Adding a
workspace member or a bench target without updating that stage makes Docker
fail before the real sources are copied. This guard catches the drift at
review time instead of in the image build.
"""

from __future__ import annotations

import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOCKERFILE = (ROOT / "Dockerfile").read_text()


def load(path: Path) -> dict:
    return tomllib.loads(path.read_text())


def main() -> int:
    members = load(ROOT / "Cargo.toml")["workspace"]["members"]
    copied = set(
        re.findall(r"COPY\s+crates/([^/\s]+)/Cargo\.toml", DOCKERFILE)
    )
    missing = [member for member in members if member.split("/")[-1] not in copied]

    # Bench targets need a dummy file too: cargo parses the [[bench]] target
    # before the real sources are copied.
    for member in members:
        manifest_path = ROOT / member / "Cargo.toml"
        if not manifest_path.is_file():
            continue
        manifest = load(manifest_path)
        for bench in manifest.get("bench", []):
            name = bench.get("name")
            if not name:
                continue
            rel = bench.get("path", f"benches/{name}.rs")
            needle = f"{member}/{rel}"
            if needle not in DOCKERFILE:
                missing.append(needle)

    if missing:
        print(
            "ERROR: Dockerfile builder stage is missing workspace entries:",
            file=sys.stderr,
        )
        for entry in missing:
            print(f"  - {entry}", file=sys.stderr)
        return 1

    print(
        f"OK - Docker builder covers {len(members)} workspace members "
        "and their bench targets"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
