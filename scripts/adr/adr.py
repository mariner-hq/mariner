#!/usr/bin/env python3
"""ADR format + index + enforcement-registry checker.

Commands:
    check            Validate every ADR and the generated index.
    index --write    Rewrite .agents/decisions/README.md from ADR metadata.
    index --check    Fail if README.md is stale.
    guards           Print the deduplicated enforcement scripts.

Stdlib only so CI needs nothing beyond Python 3.
"""

from __future__ import annotations

import argparse
import os
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DECISIONS = ROOT / ".agents" / "decisions"
INDEX = DECISIONS / "README.md"
TEMPLATE = DECISIONS / "_TEMPLATE.md"

ALLOWED_STATUS = {"accepted", "amended", "superseded", "deprecated", "policy"}
ALLOWED_AREA = {"backend", "api", "frontend", "process", "docs", "release"}
MAX_LINES = 90
REQUIRED_KEYS = ("id", "title", "status", "area", "date", "enforced_by")

DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
FILE_RE = re.compile(r"^(\d{3})-[a-z0-9.-]+\.md$")
H1_RE = re.compile(r"^# ADR-(\d{3}|premise): (.+)$")


@dataclass
class Adr:
    path: Path
    meta: dict[str, object] = field(default_factory=dict)
    body: str = ""
    errors: list[str] = field(default_factory=list)

    @property
    def id(self) -> str:
        return str(self.meta.get("id", ""))

    @property
    def title(self) -> str:
        return str(self.meta.get("title", ""))

    @property
    def status(self) -> str:
        return str(self.meta.get("status", ""))

    @property
    def area(self) -> str:
        return str(self.meta.get("area", ""))

    @property
    def enforced_by(self) -> list[str]:
        raw = self.meta.get("enforced_by", [])
        return [str(item) for item in raw] if isinstance(raw, list) else []


def parse_list_scalar(value: str) -> list[str]:
    value = value.strip()
    if value.startswith("[") and value.endswith("]"):
        inner = value[1:-1].strip()
        if not inner:
            return []
        return [item.strip().strip("'\"") for item in inner.split(",")]
    return [value.strip().strip("'\"")] if value else []


def parse_front_matter(text: str, path: Path) -> tuple[dict[str, object], str, list[str]]:
    errors: list[str] = []
    if not text.startswith("---\n"):
        return {}, text, [f"{path.name}: missing YAML front-matter (--- block)"]
    end = text.find("\n---\n", 4)
    if end == -1:
        return {}, text, [f"{path.name}: unterminated front-matter"]
    raw = text[4:end]
    body = text[end + 5 :].lstrip("\n")
    meta: dict[str, object] = {}
    current_list: str | None = None
    for line in raw.splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if line.startswith("  - ") or line.startswith("- "):
            if current_list is None:
                errors.append(f"{path.name}: list item without a key")
                continue
            meta.setdefault(current_list, [])
            assert isinstance(meta[current_list], list)
            meta[current_list].append(line.split("-", 1)[1].strip().strip("'\""))
            continue
        if ":" not in line:
            errors.append(f"{path.name}: malformed front-matter line: {line!r}")
            continue
        key, value = line.split(":", 1)
        key = key.strip()
        value = value.strip()
        if not value:
            current_list = key
            meta[key] = []
        else:
            current_list = None
            if value.startswith("["):
                meta[key] = parse_list_scalar(value)
            else:
                meta[key] = value.strip("'\"")
    return meta, body, errors


def load(path: Path) -> Adr:
    text = path.read_text(encoding="utf-8")
    meta, body, errors = parse_front_matter(text, path)
    adr = Adr(path=path, meta=meta, body=body, errors=errors)
    return adr


def adr_files() -> list[Path]:
    files = []
    for path in sorted(DECISIONS.glob("*.md")):
        if path.name in {INDEX.name, TEMPLATE.name}:
            continue
        if path.name == "founding-premise.md" or FILE_RE.match(path.name):
            files.append(path)
    return files


def expected_id(path: Path) -> str:
    if path.name == "founding-premise.md":
        return "premise"
    match = FILE_RE.match(path.name)
    assert match is not None
    return match.group(1)


def validate(adr: Adr) -> None:
    name = adr.path.name
    if adr.errors:
        return
    for key in REQUIRED_KEYS:
        if key not in adr.meta:
            adr.errors.append(f"{name}: missing front-matter key `{key}`")
    if adr.errors:
        return

    if adr.id != expected_id(adr.path):
        adr.errors.append(
            f"{name}: id `{adr.id}` does not match filename (expected `{expected_id(adr.path)}`)"
        )
    if adr.status not in ALLOWED_STATUS:
        adr.errors.append(
            f"{name}: status `{adr.status}` not in {sorted(ALLOWED_STATUS)}"
        )
    if adr.area not in ALLOWED_AREA:
        adr.errors.append(f"{name}: area `{adr.area}` not in {sorted(ALLOWED_AREA)}")
    if not DATE_RE.match(str(adr.meta.get("date", ""))):
        adr.errors.append(f"{name}: date must be YYYY-MM-DD")

    if not adr.body.startswith(f"# ADR-{adr.id}: "):
        adr.errors.append(
            f"{name}: first body line must be `# ADR-{adr.id}: <title>`"
        )
    else:
        h1 = adr.body.splitlines()[0]
        match = H1_RE.match(h1)
        if match is None:
            adr.errors.append(f"{name}: malformed H1: {h1!r}")
        elif match.group(2).strip() != adr.title:
            adr.errors.append(
                f"{name}: H1 title `{match.group(2).strip()}` != front-matter title `{adr.title}`"
            )

    if "## Rule" not in adr.body:
        adr.errors.append(f"{name}: missing `## Rule` section")
    if "## Enforcement" not in adr.body:
        adr.errors.append(f"{name}: missing `## Enforcement` section")

    lines = adr.path.read_text(encoding="utf-8").count("\n") + 1
    if lines > MAX_LINES:
        adr.errors.append(
            f"{name}: {lines} lines exceeds the {MAX_LINES}-line budget; "
            "move rationale to docs/architecture.md or a feature doc"
        )

    enforced = adr.enforced_by
    if adr.status == "policy":
        if enforced:
            adr.errors.append(f"{name}: a policy ADR must not declare an enforced_by gate")
    elif not enforced:
        adr.errors.append(
            f"{name}: `enforced_by` must list a real gate (or mark the ADR `status: policy`)"
        )
    for rel in enforced:
        target = (ROOT / rel).resolve()
        try:
            target.relative_to(ROOT.resolve())
        except ValueError:
            adr.errors.append(f"{name}: enforcement path escapes the repo: {rel}")
            continue
        if not target.exists():
            adr.errors.append(f"{name}: enforcement target does not exist: {rel}")
        elif target.suffix == ".sh" and not os.access(target, os.X_OK):
            adr.errors.append(f"{name}: enforcement script is not executable: {rel}")
        elif target.suffix in {".rs", ".ts", ".tsx"}:
            source = target.read_text(encoding="utf-8", errors="replace")
            if not re.search(r"#\[(?:tokio::)?test\]|\bit\(|\btest\(", source):
                adr.errors.append(
                    f"{name}: test-backed gate has no test markers: {rel}"
                )


def generate_index(adrs: list[Adr]) -> str:
    intro = (
        "# Architecture decisions (ADR series)\n\n"
        "Read the founding premise first, then ADR-012 (*Documentation*), then "
        "the ADRs whose **Area** matches the task, plus any ADR named in the "
        "task description. ADRs with `status: policy` are binding judgment "
        "rules but are not machine-enforced.\n\n"
        "The table below is generated from the ADRs' front-matter by "
        "`python3 scripts/adr/adr.py index --write`; never edit it by hand.\n\n"
        "| ADR | Title | Area | Status | Enforcement |\n"
        "|---|---|---|---|---|\n"
    )
    rows = []
    ordered = sorted(adrs, key=lambda a: (0 if a.id == "premise" else 1, a.id))
    for adr in ordered:
        label = "founding premise" if adr.id == "premise" else f"ADR-{adr.id}"
        if adr.status == "policy":
            gate = "policy (not machine-enforced)"
        else:
            gate = ", ".join(f"`{Path(g).name}`" for g in adr.enforced_by)
        rows.append(
            f"| [{label}]({adr.path.name}) | {adr.title.replace('|', '\\|')} | {adr.area} | {adr.status} | {gate} |"
        )
    return intro + "\n".join(rows) + "\n"


def unexpected_files() -> list[str]:
    known = {INDEX.name, TEMPLATE.name}
    errors = []
    for path in sorted(DECISIONS.glob("*.md")):
        if path.name in known or path.name == "founding-premise.md":
            continue
        if not FILE_RE.match(path.name):
            errors.append(
                f"{path.name}: unexpected ADR filename (expected NNN-kebab-title.md)"
            )
    return errors


def cmd_check() -> int:
    adrs = [load(path) for path in adr_files()]
    for adr in adrs:
        validate(adr)
    errors = unexpected_files()
    errors += [error for adr in adrs for error in adr.errors]
    seen = set()
    for adr in adrs:
        if adr.id in seen:
            errors.append(f"duplicate ADR id: {adr.id}")
        seen.add(adr.id)

    if not INDEX.exists():
        errors.append("missing .agents/decisions/README.md")
    else:
        expected = generate_index(adrs)
        if INDEX.read_text(encoding="utf-8") != expected:
            errors.append(
                "README.md is stale — run `python3 scripts/adr/adr.py index --write`"
            )

    if errors:
        for error in errors:
            print(f"ERROR: {error}", file=sys.stderr)
        return 1
    print(f"OK - {len(adrs)} ADRs: format, index, and enforcement registry clean")
    return 0


def cmd_index(write: bool) -> int:
    adrs = [load(path) for path in adr_files()]
    for adr in adrs:
        validate(adr)
    errors = [error for adr in adrs for error in adr.errors]
    seen = set()
    for adr in adrs:
        if adr.id in seen:
            errors.append(f"duplicate ADR id: {adr.id}")
        seen.add(adr.id)
    if errors:
        for error in errors:
            print(f"ERROR: {error}", file=sys.stderr)
        return 1
    expected = generate_index(adrs)
    if write:
        INDEX.write_text(expected, encoding="utf-8")
        print(f"wrote {INDEX.relative_to(ROOT)}")
        return 0
    if not INDEX.exists() or INDEX.read_text(encoding="utf-8") != expected:
        print("ERROR: README.md is stale", file=sys.stderr)
        return 1
    print("OK - ADR index is current")
    return 0


def cmd_guards() -> int:
    adrs = [load(path) for path in adr_files()]
    gates: list[str] = []
    for adr in adrs:
        for gate in adr.enforced_by:
            if gate not in gates:
                gates.append(gate)
    for gate in gates:
        print(gate)
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("check")
    index = sub.add_parser("index")
    index.add_argument("--write", action="store_true")
    sub.add_parser("guards")
    args = parser.parse_args()
    if args.command == "check":
        return cmd_check()
    if args.command == "index":
        return cmd_index(args.write)
    return cmd_guards()


if __name__ == "__main__":
    raise SystemExit(main())
