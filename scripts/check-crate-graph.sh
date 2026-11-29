#!/usr/bin/env bash
# Enforce the ADR-073 crate graph.
#
# - Every workspace crate's *normal* (non-dev, non-build) dependency on another
#   workspace crate must be an allowed edge.
# - `crates/api` must never reference `mariner_core::boot` (the binary-only
#   surface; ADR-073 §5).
#
# Dev-dependencies are ignored here: they are test-only and are governed by
# ADR-018's test-utils pattern.
set -euo pipefail

cd "$(dirname "$0")/.."

python3 - <<'PY'
import json, subprocess, sys

# crate (dir/package name) -> set of allowed *workspace* normal deps
ALLOWED = {
    "mariner":           {"api", "mariner-core"},
    "api":               {"mariner-core"},
    "mariner-compat-jellyfin": {"mariner-core"},
    "mariner-core":      {"mariner-db", "mariner-providers", "mariner-media",
                          "mariner-subtitles", "mariner-markers", "mariner-naming", "mariner-types"},
    "mariner-db":        {"mariner-types"},
    "mariner-providers": {"mariner-types"},
    "mariner-media":     {"mariner-types"},
    "mariner-subtitles": {"mariner-types"},
    "mariner-markers":   {"mariner-types"},
    "mariner-naming":    {"mariner-types"},
    "mariner-types":     set(),
    "mariner-bench":     {"mariner-core", "mariner-db", "mariner-types",
                          "mariner-providers", "mariner-media", "mariner-markers",
                          "mariner-naming"},
    "mariner-chaos":     {"mariner-core", "mariner-db"},
}

meta = json.loads(subprocess.run(
    ["cargo", "metadata", "--no-deps", "--format-version", "1"],
    capture_output=True, text=True, check=True,
).stdout)

workspace_names = {p["name"] for p in meta["packages"]}
violations = []
for pkg in meta["packages"]:
    name = pkg["name"]
    if name not in ALLOWED:
        # A new workspace crate must be added to the table above.
        violations.append(f"crate `{name}` is not in the allowed-edge table; add it to scripts/check-crate-graph.sh")
        continue
    for dep in pkg["dependencies"]:
        if dep.get("kind") is not None:
            continue  # dev/build deps are not part of the production graph
        if dep["name"] in workspace_names and dep["name"] not in ALLOWED[name]:
            violations.append(f"{name} -> {dep['name']} is not an allowed edge (ADR-073)")

if violations:
    print("ERROR: crate graph violations:", file=sys.stderr)
    for v in violations:
        print("  " + v, file=sys.stderr)
    sys.exit(1)
print("OK - crate graph matches ADR-073")
PY

# The API crate must never reach the binary-only boot surface.
if grep -rn "mariner_core::boot\|mariner_db::boot" crates/api/src 2>/dev/null; then
    echo "ERROR: crates/api references mariner_core::boot (binary-only; ADR-073 §5)" >&2
    exit 1
fi
echo "OK - api does not reference the boot surface"
