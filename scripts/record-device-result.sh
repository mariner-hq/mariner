#!/usr/bin/env bash
# Append one validated real-device result to the T10 streaming matrix.
#
#   scripts/record-device-result.sh --device chrome-desktop \
#     --app "Chrome 142.0.7444.175 (macOS 15.1)" \
#     --server-commit f815f2fb --cell hls --result pass \
#     --evidence "https://example.invalid/run/123" \
#     --start pass --seek pass --pause pass --desync pass \
#     --error-state pass --no-orphan pass \
#     --notes "cold start 3.8 s; two 10 s and two 60 s seeks"
#
# Modes:
#   record   append one result (default)
#   check    validate every line in the results file
#   list     render recorded results as a Markdown table
#
# The results file is JSONL, append-only. The matrix prose lives in
# docs/features/device-matrix.md; this helper never touches it.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RESULTS="$ROOT/docs/features/device-matrix/results.jsonl"

usage() {
  cat <<'EOF'
Usage: scripts/record-device-result.sh [record|check|list] [options]

record options (all required unless noted):
  --device <id>            chrome-desktop | edge-desktop | firefox-desktop |
                           safari-desktop | android-chrome |
                           android-tv-chromecast | android-tv-shield |
                           samsung-tizen | lg-webos | apple-tv-swiftfin |
                           apple-tv-infuse | android-findroid
  --app <name + version>   client/app and OS/hardware version
  --server-commit <sha>    Mariner commit (7-40 hex) or "n/a" for blocked/not-run
  --cell <id>              direct | remux | hls | hevc | av1 |
                           subtitles-text | burn-in | audio-track-selection
  --result <enum>          pass | fail | blocked | not-run
  --evidence <url|path>    required for pass/fail (recording, HAR, logs, issue)
  --notes <text>           required for fail/blocked/not-run
  --blocked-on <reason>    required for blocked (e.g. "C1 not mounted")
  --start <pass|fail|na>   cold start < 5 s
  --seek <pass|fail|na>    +/-10 s and +/-60 s seeks
  --pause <pass|fail|na>   pause >= 30 s then resume
  --desync <pass|fail|na>  30 min continuous, no A/V drift
  --error-state <...>      failure shows an error, never a spinner/black frame
  --no-orphan <...>        no ffmpeg child after close/error
  --file <path>            alternate JSONL file (default: the checked-in one)
  --force                  allow appending an identical record

A "pass" requires all six checks to be present and "pass". A "fail" requires
at least one check to be "fail". Blocked/not-run records carry no checks.

check/list options:
  --file <path>            validate/render a specific JSONL file
EOF
}

MODE="record"
case "${1:-}" in
  record | check | list) MODE="$1"; shift ;;
  -h | --help) usage; exit 0 ;;
  --*) : ;;
  "") : ;;
  *) echo "ERROR: unknown mode '$1'" >&2; usage >&2; exit 2 ;;
esac

DEVICE=""
APP=""
COMMIT=""
CELL=""
RESULT=""
EVIDENCE=""
NOTES=""
BLOCKED_ON=""
CHECK_START=""
CHECK_SEEK=""
CHECK_PAUSE=""
CHECK_DESYNC=""
CHECK_ERROR=""
CHECK_ORPHAN=""
FORCE=0

while [ $# -gt 0 ]; do
  case "$1" in
    --device) [ $# -ge 2 ] || { echo "ERROR: --device needs a value" >&2; exit 2; }; DEVICE="$2"; shift 2 ;;
    --app) [ $# -ge 2 ] || { echo "ERROR: --app needs a value" >&2; exit 2; }; APP="$2"; shift 2 ;;
    --server-commit) [ $# -ge 2 ] || { echo "ERROR: --server-commit needs a value" >&2; exit 2; }; COMMIT="$2"; shift 2 ;;
    --cell) [ $# -ge 2 ] || { echo "ERROR: --cell needs a value" >&2; exit 2; }; CELL="$2"; shift 2 ;;
    --result) [ $# -ge 2 ] || { echo "ERROR: --result needs a value" >&2; exit 2; }; RESULT="$2"; shift 2 ;;
    --evidence) [ $# -ge 2 ] || { echo "ERROR: --evidence needs a value" >&2; exit 2; }; EVIDENCE="$2"; shift 2 ;;
    --notes) [ $# -ge 2 ] || { echo "ERROR: --notes needs a value" >&2; exit 2; }; NOTES="$2"; shift 2 ;;
    --blocked-on) [ $# -ge 2 ] || { echo "ERROR: --blocked-on needs a value" >&2; exit 2; }; BLOCKED_ON="$2"; shift 2 ;;
    --start) [ $# -ge 2 ] || { echo "ERROR: --start needs a value" >&2; exit 2; }; CHECK_START="$2"; shift 2 ;;
    --seek) [ $# -ge 2 ] || { echo "ERROR: --seek needs a value" >&2; exit 2; }; CHECK_SEEK="$2"; shift 2 ;;
    --pause) [ $# -ge 2 ] || { echo "ERROR: --pause needs a value" >&2; exit 2; }; CHECK_PAUSE="$2"; shift 2 ;;
    --desync) [ $# -ge 2 ] || { echo "ERROR: --desync needs a value" >&2; exit 2; }; CHECK_DESYNC="$2"; shift 2 ;;
    --error-state) [ $# -ge 2 ] || { echo "ERROR: --error-state needs a value" >&2; exit 2; }; CHECK_ERROR="$2"; shift 2 ;;
    --no-orphan) [ $# -ge 2 ] || { echo "ERROR: --no-orphan needs a value" >&2; exit 2; }; CHECK_ORPHAN="$2"; shift 2 ;;
    --file) [ $# -ge 2 ] || { echo "ERROR: --file needs a value" >&2; exit 2; }; RESULTS="$2"; shift 2 ;;
    --force) FORCE=1; shift ;;
    -h | --help) usage; exit 0 ;;
    *) echo "ERROR: unknown argument '$1'" >&2; usage >&2; exit 2 ;;
  esac
done

export REC_MODE="$MODE"
export REC_RESULTS="$RESULTS"
export REC_DEVICE="$DEVICE"
export REC_APP="$APP"
export REC_COMMIT="$COMMIT"
export REC_CELL="$CELL"
export REC_RESULT="$RESULT"
export REC_EVIDENCE="$EVIDENCE"
export REC_NOTES="$NOTES"
export REC_BLOCKED_ON="$BLOCKED_ON"
export REC_CHECK_START="$CHECK_START"
export REC_CHECK_SEEK="$CHECK_SEEK"
export REC_CHECK_PAUSE="$CHECK_PAUSE"
export REC_CHECK_DESYNC="$CHECK_DESYNC"
export REC_CHECK_ERROR="$CHECK_ERROR"
export REC_CHECK_ORPHAN="$CHECK_ORPHAN"
export REC_FORCE="$FORCE"

python3 - <<'PY'
from __future__ import annotations

import json
import os
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

DEVICES = {
    "chrome-desktop": "Chrome (desktop)",
    "edge-desktop": "Edge (desktop)",
    "firefox-desktop": "Firefox (desktop)",
    "safari-desktop": "Safari (desktop)",
    "android-chrome": "Chrome (Android)",
    "android-tv-chromecast": "Chromecast with Google TV",
    "android-tv-shield": "NVIDIA Shield (Android TV)",
    "samsung-tizen": "Samsung Tizen",
    "lg-webos": "LG webOS",
    "apple-tv-swiftfin": "Apple TV (Swiftfin)",
    "apple-tv-infuse": "Apple TV (Infuse)",
    "android-findroid": "Android (Findroid)",
}

CELLS = {
    "direct": "direct play",
    "remux": "remux",
    "hls": "HLS transcode",
    "hevc": "HEVC",
    "av1": "AV1",
    "subtitles-text": "text subtitles",
    "burn-in": "subtitle burn-in",
    "audio-track-selection": "audio-track selection",
}

CHECKS = {
    "start_under_5s": ("REC_CHECK_START", "start"),
    "seek_10s_60s": ("REC_CHECK_SEEK", "seek"),
    "pause_resume": ("REC_CHECK_PAUSE", "pause"),
    "no_desync_30min": ("REC_CHECK_DESYNC", "desync"),
    "error_state_honest": ("REC_CHECK_ERROR", "error-state"),
    "no_orphan_ffmpeg": ("REC_CHECK_ORPHAN", "no-orphan"),
}

RESULTS_ENUM = ("pass", "fail", "blocked", "not-run")
CHECK_ENUM = ("pass", "fail", "na")
TOP_KEYS = {
    "schema_version",
    "device",
    "app_version",
    "server_commit",
    "cell",
    "result",
    "checks",
    "blocked_on",
    "evidence",
    "notes",
    "recorded_at",
}
HEX = re.compile(r"^[0-9a-fA-F]{7,40}$")
TIMESTAMP = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")


def fail(msg: str) -> None:
    print(f"ERROR: {msg}", file=sys.stderr)
    sys.exit(2)


def validate(record: dict) -> list[str]:
    errors: list[str] = []
    unknown = set(record) - TOP_KEYS
    if unknown:
        errors.append(f"unknown field(s): {', '.join(sorted(unknown))}")
    if record.get("schema_version") != 1:
        errors.append("schema_version must be 1")

    for field in ("device", "app_version", "server_commit", "cell", "result"):
        value = record.get(field)
        if not isinstance(value, str) or not value.strip():
            errors.append(f"{field} must be a non-empty string")

    device = record.get("device")
    if isinstance(device, str) and device not in DEVICES:
        errors.append(f"unknown device '{device}' (see --help)")
    cell = record.get("cell")
    if isinstance(cell, str) and cell not in CELLS:
        errors.append(f"unknown cell '{cell}' (see --help)")

    result = record.get("result")
    if isinstance(result, str) and result not in RESULTS_ENUM:
        errors.append(f"result must be one of: {', '.join(RESULTS_ENUM)}")

    for field in ("app_version", "server_commit", "evidence", "notes", "blocked_on"):
        value = record.get(field)
        if isinstance(value, str) and ("\n" in value or "\r" in value):
            errors.append(f"{field} must be a single line")

    commit = record.get("server_commit")
    if isinstance(commit, str) and commit.strip():
        if result in ("pass", "fail"):
            if not HEX.fullmatch(commit):
                errors.append("server_commit must be 7-40 hex characters for pass/fail")
        elif commit != "n/a" and not HEX.fullmatch(commit):
            errors.append('server_commit must be a commit hash or "n/a" for blocked/not-run')

    checks = record.get("checks")
    if checks is not None and not isinstance(checks, dict):
        errors.append("checks must be an object")
        checks = None
    if isinstance(checks, dict):
        for key, value in checks.items():
            if key not in CHECKS:
                errors.append(f"unknown check '{key}'")
            elif value not in CHECK_ENUM:
                errors.append(f"check '{key}' must be pass, fail or na")

    if result == "pass":
        if checks is None:
            errors.append("a pass requires all six checks")
        else:
            missing = [key for key in CHECKS if key not in checks]
            if missing:
                errors.append(f"a pass is missing check(s): {', '.join(missing)}")
            not_pass = sorted(key for key, value in checks.items() if value != "pass")
            if not_pass:
                errors.append(
                    "a pass requires every check to be 'pass'; "
                    f"these are not: {', '.join(not_pass)}"
                )
        if not record.get("evidence"):
            errors.append("a pass requires --evidence")
    elif result == "fail":
        if checks is None:
            errors.append("a fail requires the checks that failed")
        elif "fail" not in checks.values():
            errors.append("a fail requires at least one check to be 'fail'")
        if not record.get("evidence"):
            errors.append("a fail requires --evidence")
        if not record.get("notes"):
            errors.append("a fail requires --notes explaining the failure")
    elif result == "blocked":
        if not record.get("blocked_on"):
            errors.append("a blocked cell requires --blocked-on")
        if not record.get("notes"):
            errors.append("a blocked cell requires --notes")
        if checks:
            errors.append("blocked records carry no checks")
    elif result == "not-run":
        if not record.get("notes"):
            errors.append("a not-run record requires --notes (what is missing)")
        if checks:
            errors.append("not-run records carry no checks")

    if record.get("blocked_on") and result != "blocked":
        errors.append("blocked_on is only valid for blocked results")

    recorded_at = record.get("recorded_at")
    if not isinstance(recorded_at, str) or not TIMESTAMP.fullmatch(recorded_at):
        errors.append("recorded_at must be an ISO-8601 UTC timestamp")

    return errors


def read_records(path: Path) -> tuple[list[dict], list[str]]:
    records: list[dict] = []
    errors: list[str] = []
    if not path.exists():
        return records, [f"{path} does not exist"]
    for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        try:
            record = json.loads(line)
        except json.JSONDecodeError as exc:
            errors.append(f"line {lineno}: invalid JSON ({exc})")
            continue
        if not isinstance(record, dict):
            errors.append(f"line {lineno}: record must be a JSON object")
            continue
        for error in validate(record):
            errors.append(f"line {lineno}: {error}")
        records.append(record)
    return records, errors


def markdown_cell(value: object) -> str:
    text = "" if value is None else str(value)
    return text.replace("|", "\\|").replace("\n", " ")


def main() -> int:
    mode = os.environ["REC_MODE"]
    path = Path(os.environ["REC_RESULTS"])
    records, errors = read_records(path)

    if mode == "check":
        if errors:
            print("\n".join(errors), file=sys.stderr)
            print(f"FAIL - {len(errors)} problem(s)", file=sys.stderr)
            return 1
        print(f"OK - {len(records)} device result(s) valid in {path}")
        return 0

    if mode == "list":
        if errors:
            print("\n".join(errors), file=sys.stderr)
            print("FAIL - fix the invalid record(s) before rendering", file=sys.stderr)
            return 1
        if not records:
            print(
                "No device results recorded yet - every matrix cell is "
                "not-run or blocked (see docs/features/device-matrix.md)."
            )
            return 0
        print("| Device | Cell | Result | App / OS | Server commit | Checks | Evidence | Notes |")
        print("|---|---|---|---|---|---|---|---|")
        for record in records:
            checks = record.get("checks") or {}
            checks_text = ", ".join(f"{key}={value}" for key, value in checks.items())
            print(
                "| {device} | {cell} | {result} | {app} | {commit} | {checks} | "
                "{evidence} | {notes} |".format(
                    device=markdown_cell(record.get("device")),
                    cell=markdown_cell(record.get("cell")),
                    result=markdown_cell(record.get("result")),
                    app=markdown_cell(record.get("app_version")),
                    commit=markdown_cell(record.get("server_commit")),
                    checks=markdown_cell(checks_text or "-"),
                    evidence=markdown_cell(record.get("evidence") or "-"),
                    notes=markdown_cell(record.get("notes") or "-"),
                )
            )
        return 0

    record: dict = {
        "schema_version": 1,
        "device": os.environ["REC_DEVICE"].strip(),
        "app_version": os.environ["REC_APP"].strip(),
        "server_commit": os.environ["REC_COMMIT"].strip(),
        "cell": os.environ["REC_CELL"].strip(),
        "result": os.environ["REC_RESULT"].strip(),
    }
    checks = {}
    for key, (env_name, _flag) in CHECKS.items():
        value = os.environ[env_name].strip()
        if value:
            checks[key] = value
    if checks:
        record["checks"] = checks

    blocked_on = os.environ["REC_BLOCKED_ON"].strip()
    if blocked_on:
        record["blocked_on"] = blocked_on
    evidence = os.environ["REC_EVIDENCE"].strip()
    if evidence:
        record["evidence"] = evidence
    notes = os.environ["REC_NOTES"].strip()
    if notes:
        record["notes"] = notes
    record["recorded_at"] = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

    errors = validate(record)
    if errors:
        print("\n".join(f"ERROR: {error}" for error in errors), file=sys.stderr)
        return 2

    if not os.environ["REC_FORCE"] == "1":
        comparable = {key: value for key, value in record.items() if key != "recorded_at"}
        for index, existing in enumerate(records, 1):
            existing_comparable = {
                key: value for key, value in existing.items() if key != "recorded_at"
            }
            if existing_comparable == comparable:
                print(
                    f"ERROR: an identical record already exists on line {index}; "
                    "pass --force to append it again",
                    file=sys.stderr,
                )
                return 2

    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a", encoding="utf-8") as handle:
        handle.write(json.dumps(record, ensure_ascii=False) + "\n")

    print(f"Appended to {path}:")
    print(json.dumps(record, ensure_ascii=False, indent=2))
    print(
        "\nNext: update this device/cell in docs/features/device-matrix.md "
        f"to '{record['result'].upper()}' if this is the latest row for it."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
PY
