#!/usr/bin/env bash
# Append one validated result to the Mariner playback acceptance matrix.
#
#   scripts/record-device-result.sh --matrix client \
#     --device chrome-desktop \
#     --app "Chrome 142.0.7444.175 (macOS 15.1)" \
#     --server-version 0.4.0 --server-commit f815f2fb \
#     --server-hardware "NAS Intel iGPU" \
#     --cell hls --result pass \
#     --evidence "https://example.invalid/run/123" \
#     --start pass --seek pass --pause pass \
#     --error-state pass --no-orphan pass \
#     --notes "cold start 3.8 s; two 10 s and two 60 s seeks"
#
#   scripts/record-device-result.sh --matrix server \
#     --device amd-vaapi --app "ffmpeg 9.0.1 (Linux 6.x)" \
#     --server-version 0.4.0 --server-commit f815f2fb \
#     --server-hardware "Local AMD iGPU" \
#     --cell hdr-pq --result pass --evidence "logs/run-123" \
#     --session pass --output-shape pass --feature pass \
#     --no-orphan pass --cleanup pass
#
# Modes:
#   record   append one result (default)
#   check    validate every line in the results file
#   list     render recorded results as a Markdown table
#
# The results file is JSONL, append-only. The matrix prose lives in
# docs/qa/device-matrix.md; this helper never touches it.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
RESULTS="$ROOT/docs/qa/device-matrix/results.jsonl"

usage() {
  cat <<'EOF'
Usage: scripts/record-device-result.sh [record|check|list] [options]

record options:
  --matrix <client|server>      matrix table (default: client)
  --device <id>                 client device or server hardware target id
                                (alias: --target)
  --app <name + version>        client/app or server/ffmpeg stack version
  --server-version <value>      Mariner server version (e.g. 0.4.0; "n/a" if not run)
  --server-commit <sha>         Mariner commit (7-40 hex) or "n/a" for not run/blocked
  --server-hardware <text>      server hardware (e.g. "NAS Intel iGPU", "RTX 5090")
  --cell <id>                   client: direct | remux | hls | hevc-10bit |
                                hdr-pq | subtitles-srt | subtitles-pgs |
                                audio-ac3 | audio-eac3 | audio-dts
                                server adds markers-trickplay | concurrent-sessions
  --result <enum>               pass | fail | blocked | untested
  --evidence <url|path>         required for pass/fail (recording, HAR, logs, issue)
  --notes <text>                required for fail/blocked/untested
  --blocked-on <reason>         required for blocked (e.g. "burn-in")
  --start <pass|fail|na>        client: cold start < 5 s
  --seek <pass|fail|na>         client: +/-10 s and +/-60 s seeks
  --pause <pass|fail|na>        client: pause >= 30 s then resume
  --error-state <pass|fail|na>  client: failure shows an error, never a spinner
  --no-orphan <pass|fail|na>    no ffmpeg child after close/error
  --desync <pass|fail|na>       optional representative soak: 30 min, no A/V drift
  --session <pass|fail|na>      server: transcode/stream session starts and plays
  --output-shape <pass|fail|na> server: output codec/stream shape matches the cell
  --feature <pass|fail|na>      server: HDR/subtitle/audio/marker/concurrency behavior
  --cleanup <pass|fail|na>      server: session/process cleanup leaves no residue
  --file <path>                 alternate JSONL file (default: the checked-in one)
  --force                       allow appending an identical record

A client "pass" requires start, seek, pause, error-state and no-orphan all
"pass". A server "pass" requires session, output-shape, feature, no-orphan and
cleanup all "pass". `--desync` is optional per-cell; when supplied on a pass it
must be "pass". A "fail" requires at least one check to be "fail".
Blocked/untested records carry no checks.

check/list options:
  --file <path>                 validate/render a specific JSONL file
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

MATRIX="client"
DEVICE=""
APP=""
SERVER_VERSION=""
SERVER_COMMIT=""
SERVER_HARDWARE=""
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
CHECK_SESSION=""
CHECK_OUTPUT_SHAPE=""
CHECK_FEATURE=""
CHECK_CLEANUP=""
FORCE=0

while [ $# -gt 0 ]; do
  case "$1" in
    --matrix) [ $# -ge 2 ] || { echo "ERROR: --matrix needs a value" >&2; exit 2; }; MATRIX="$2"; shift 2 ;;
    --device | --target) [ $# -ge 2 ] || { echo "ERROR: --device needs a value" >&2; exit 2; }; DEVICE="$2"; shift 2 ;;
    --app) [ $# -ge 2 ] || { echo "ERROR: --app needs a value" >&2; exit 2; }; APP="$2"; shift 2 ;;
    --server-version) [ $# -ge 2 ] || { echo "ERROR: --server-version needs a value" >&2; exit 2; }; SERVER_VERSION="$2"; shift 2 ;;
    --server-commit) [ $# -ge 2 ] || { echo "ERROR: --server-commit needs a value" >&2; exit 2; }; SERVER_COMMIT="$2"; shift 2 ;;
    --server-hardware) [ $# -ge 2 ] || { echo "ERROR: --server-hardware needs a value" >&2; exit 2; }; SERVER_HARDWARE="$2"; shift 2 ;;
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
    --session) [ $# -ge 2 ] || { echo "ERROR: --session needs a value" >&2; exit 2; }; CHECK_SESSION="$2"; shift 2 ;;
    --output-shape) [ $# -ge 2 ] || { echo "ERROR: --output-shape needs a value" >&2; exit 2; }; CHECK_OUTPUT_SHAPE="$2"; shift 2 ;;
    --feature) [ $# -ge 2 ] || { echo "ERROR: --feature needs a value" >&2; exit 2; }; CHECK_FEATURE="$2"; shift 2 ;;
    --cleanup) [ $# -ge 2 ] || { echo "ERROR: --cleanup needs a value" >&2; exit 2; }; CHECK_CLEANUP="$2"; shift 2 ;;
    --file) [ $# -ge 2 ] || { echo "ERROR: --file needs a value" >&2; exit 2; }; RESULTS="$2"; shift 2 ;;
    --force) FORCE=1; shift ;;
    -h | --help) usage; exit 0 ;;
    *) echo "ERROR: unknown argument '$1'" >&2; usage >&2; exit 2 ;;
  esac
done

export REC_MODE="$MODE"
export REC_RESULTS="$RESULTS"
export REC_MATRIX="$MATRIX"
export REC_DEVICE="$DEVICE"
export REC_APP="$APP"
export REC_SERVER_VERSION="$SERVER_VERSION"
export REC_SERVER_COMMIT="$SERVER_COMMIT"
export REC_SERVER_HARDWARE="$SERVER_HARDWARE"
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
export REC_CHECK_SESSION="$CHECK_SESSION"
export REC_CHECK_OUTPUT_SHAPE="$CHECK_OUTPUT_SHAPE"
export REC_CHECK_FEATURE="$CHECK_FEATURE"
export REC_CHECK_CLEANUP="$CHECK_CLEANUP"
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
    "android-tv-chromecast": "Android TV (Chromecast)",
    "android-tv-shield": "Android TV (NVIDIA Shield)",
    "samsung-tizen": "Samsung Tizen",
    "lg-webos": "LG webOS",
    "apple-tv-swiftfin": "Apple TV (Swiftfin)",
    "apple-tv-infuse": "Apple TV (Infuse)",
    "android-findroid": "Android (Findroid)",
    "ios-safari": "Safari (iOS)",
}

HARDWARE = {
    "software": "Software (CPU)",
    "amd-vaapi": "AMD VAAPI",
    "intel-vaapi-qsv": "Intel VAAPI/QSV",
    "nvidia-nvenc-nvdec": "NVIDIA NVENC/NVDEC",
    "macos-videotoolbox": "macOS VideoToolbox",
}

CLIENT_CELLS = {
    "direct": "direct play",
    "remux": "remux",
    "hls": "HLS transcode",
    "hevc-10bit": "10-bit HEVC",
    "hdr-pq": "HDR PQ",
    "subtitles-srt": "SRT subtitles",
    "subtitles-pgs": "PGS subtitle burn-in",
    "audio-ac3": "AC3 audio",
    "audio-eac3": "EAC3 audio",
    "audio-dts": "DTS audio",
}

SERVER_CELLS = {
    **CLIENT_CELLS,
    "markers-trickplay": "markers + trickplay",
    "concurrent-sessions": "concurrent sessions",
}

CLIENT_CHECKS = {
    "start_under_5s": ("REC_CHECK_START", "start"),
    "seek_10s_60s": ("REC_CHECK_SEEK", "seek"),
    "pause_resume": ("REC_CHECK_PAUSE", "pause"),
    "error_state_honest": ("REC_CHECK_ERROR", "error-state"),
    "no_orphan_ffmpeg": ("REC_CHECK_ORPHAN", "no-orphan"),
}
SERVER_CHECKS = {
    "session_ok": ("REC_CHECK_SESSION", "session"),
    "output_shape_ok": ("REC_CHECK_OUTPUT_SHAPE", "output-shape"),
    "feature_behavior_ok": ("REC_CHECK_FEATURE", "feature"),
    "no_orphan_ffmpeg": ("REC_CHECK_ORPHAN", "no-orphan"),
    "cleanup_ok": ("REC_CHECK_CLEANUP", "cleanup"),
}
OPTIONAL_CHECKS = {
    "no_desync_30min": ("REC_CHECK_DESYNC", "desync"),
}

RESULTS_ENUM = ("pass", "fail", "blocked", "untested")
CHECK_ENUM = ("pass", "fail", "na")
TOP_KEYS = {
    "schema_version",
    "matrix",
    "target",
    "app_version",
    "server_version",
    "server_commit",
    "server_hardware",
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


def allowed_targets(matrix: str) -> dict[str, str]:
    return HARDWARE if matrix == "server" else DEVICES


def allowed_cells(matrix: str) -> dict[str, str]:
    return SERVER_CELLS if matrix == "server" else CLIENT_CELLS


def required_checks(matrix: str) -> dict[str, tuple[str, str]]:
    return SERVER_CHECKS if matrix == "server" else CLIENT_CHECKS


def all_checks(matrix: str) -> dict[str, tuple[str, str]]:
    checks = dict(required_checks(matrix))
    checks.update(OPTIONAL_CHECKS)
    return checks


def validate(record: dict) -> list[str]:
    errors: list[str] = []
    unknown = set(record) - TOP_KEYS
    if unknown:
        errors.append(f"unknown field(s): {', '.join(sorted(unknown))}")
    if record.get("schema_version") != 2:
        errors.append("schema_version must be 2")

    matrix = record.get("matrix")
    if matrix not in ("client", "server"):
        errors.append("matrix must be client or server")
        matrix = "client"

    for field in (
        "target",
        "app_version",
        "server_version",
        "server_commit",
        "server_hardware",
        "cell",
        "result",
    ):
        value = record.get(field)
        if not isinstance(value, str) or not value.strip():
            errors.append(f"{field} must be a non-empty string")

    target = record.get("target")
    if isinstance(target, str) and target not in allowed_targets(matrix):
        errors.append(
            f"unknown {matrix} target '{target}' (see docs/qa/device-matrix.md)"
        )
    cell = record.get("cell")
    if isinstance(cell, str) and cell not in allowed_cells(matrix):
        errors.append(f"unknown {matrix} cell '{cell}' (see --help)")

    result = record.get("result")
    if isinstance(result, str) and result not in RESULTS_ENUM:
        errors.append(f"result must be one of: {', '.join(RESULTS_ENUM)}")

    for field in (
        "app_version",
        "server_version",
        "server_commit",
        "server_hardware",
        "evidence",
        "notes",
        "blocked_on",
    ):
        value = record.get(field)
        if isinstance(value, str) and ("\n" in value or "\r" in value):
            errors.append(f"{field} must be a single line")

    commit = record.get("server_commit")
    if isinstance(commit, str) and commit.strip():
        if result in ("pass", "fail"):
            if not HEX.fullmatch(commit):
                errors.append("server_commit must be 7-40 hex characters for pass/fail")
        elif commit != "n/a" and not HEX.fullmatch(commit):
            errors.append(
                'server_commit must be a commit hash or "n/a" for blocked/untested'
            )
    version = record.get("server_version")
    if (
        result in ("pass", "fail")
        and isinstance(version, str)
        and version.strip().lower() in ("n/a", "unknown", "")
    ):
        errors.append("server_version must name the tested server version for pass/fail")
    hardware = record.get("server_hardware")
    if (
        result in ("pass", "fail")
        and isinstance(hardware, str)
        and hardware.strip().lower() in ("n/a", "unknown", "")
    ):
        errors.append("server_hardware must name the tested hardware for pass/fail")

    checks = record.get("checks")
    if checks is not None and not isinstance(checks, dict):
        errors.append("checks must be an object")
        checks = None
    allowed = all_checks(matrix)
    if isinstance(checks, dict):
        for key, value in checks.items():
            if key not in allowed:
                errors.append(f"unknown check '{key}'")
            elif value not in CHECK_ENUM:
                errors.append(f"check '{key}' must be pass, fail or na")

    if result == "pass":
        required = required_checks(matrix)
        if checks is None:
            errors.append(
                f"a pass requires all checks: {', '.join(sorted(required))}"
            )
        else:
            missing = [key for key in required if key not in checks]
            if missing:
                errors.append(
                    f"a pass is missing check(s): {', '.join(sorted(missing))}"
                )
            not_pass = sorted(
                key for key, value in checks.items() if value != "pass"
            )
            if not_pass:
                errors.append(
                    "a pass requires every present check to be 'pass'; "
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
    elif result == "untested":
        if not record.get("notes"):
            errors.append("an untested row requires --notes (what is missing)")
        if checks:
            errors.append("untested records carry no checks")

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
        print(f"OK - {len(records)} matrix result(s) valid in {path}")
        return 0

    if mode == "list":
        if errors:
            print("\n".join(errors), file=sys.stderr)
            print("FAIL - fix the invalid record(s) before rendering", file=sys.stderr)
            return 1
        if not records:
            print(
                "No matrix results recorded yet - every cell is UNTESTED "
                "(see docs/qa/device-matrix.md)."
            )
            return 0
        print(
            "| Matrix | Target | Cell | Result | Server version | Server commit | "
            "Server hardware | App / OS | Checks | Evidence | Notes |"
        )
        print("|---|---|---|---|---|---|---|---|---|---|---|")
        for record in records:
            checks = record.get("checks") or {}
            checks_text = ", ".join(f"{key}={value}" for key, value in checks.items())
            print(
                "| {matrix} | {target} | {cell} | {result} | {version} | {commit} | "
                "{hardware} | {app} | {checks} | {evidence} | {notes} |".format(
                    matrix=markdown_cell(record.get("matrix")),
                    target=markdown_cell(record.get("target")),
                    cell=markdown_cell(record.get("cell")),
                    result=markdown_cell(record.get("result")),
                    version=markdown_cell(record.get("server_version")),
                    commit=markdown_cell(record.get("server_commit")),
                    hardware=markdown_cell(record.get("server_hardware")),
                    app=markdown_cell(record.get("app_version")),
                    checks=markdown_cell(checks_text or "-"),
                    evidence=markdown_cell(record.get("evidence") or "-"),
                    notes=markdown_cell(record.get("notes") or "-"),
                )
            )
        return 0

    matrix = os.environ["REC_MATRIX"].strip()
    record: dict = {
        "schema_version": 2,
        "matrix": matrix,
        "target": os.environ["REC_DEVICE"].strip(),
        "app_version": os.environ["REC_APP"].strip(),
        "server_version": os.environ["REC_SERVER_VERSION"].strip(),
        "server_commit": os.environ["REC_SERVER_COMMIT"].strip(),
        "server_hardware": os.environ["REC_SERVER_HARDWARE"].strip(),
        "cell": os.environ["REC_CELL"].strip(),
        "result": os.environ["REC_RESULT"].strip(),
    }
    checks = {}
    for key, (env_name, _flag) in all_checks(matrix).items():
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
        "\nNext: update the latest result for this target/cell in "
        "docs/qa/device-matrix.md."
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
PY
