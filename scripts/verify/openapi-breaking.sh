#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

# Enforce the additive-only `/api/v1` contract: compare the base ref's checked-in
# spec with the current working-tree spec using oasdiff. Fail on both definite
# breaking changes (ERR) and undecidable ones (WARN); the only bypass is the
# `api-breaking-change` label checked by the CI job.
#
# Requires oasdiff on PATH. CI installs the pinned, checksum-verified binary;
# locally install the same release (see CONTRIBUTING.md).
BASE="${OPENAPI_BASE_REF:-origin/main}"
while [ $# -gt 0 ]; do
  case "$1" in
    --base=*) BASE="${1#--base=}" ;;
    *)
      echo "ERROR: unknown argument: $1 (supported: --base=<ref>)" >&2
      exit 2
      ;;
  esac
  shift
done

OASDIFF_VERSION="1.46.0"
if ! command -v oasdiff >/dev/null 2>&1; then
  echo "ERROR: oasdiff not found on PATH; install oasdiff v${OASDIFF_VERSION} (see CONTRIBUTING.md)" >&2
  exit 2
fi
actual_version="$(oasdiff --version 2>/dev/null | awk '{print $NF}')"
if [ "$actual_version" != "$OASDIFF_VERSION" ]; then
  echo "ERROR: oasdiff v${OASDIFF_VERSION} required (found ${actual_version:-unknown}); see CONTRIBUTING.md" >&2
  exit 2
fi

if [ ! -f openapi/spec.json ]; then
  echo "ERROR: openapi/spec.json is missing" >&2
  exit 2
fi

if ! git rev-parse --verify "${BASE}^{commit}" >/dev/null 2>&1; then
  echo "ERROR: base ref '${BASE}' is not a commit (fetch it or pass --base=<ref>)" >&2
  exit 2
fi

base_commit="$(git merge-base "$BASE" HEAD || true)"
if [ -z "$base_commit" ]; then
  echo "ERROR: no merge base between '${BASE}' and HEAD" >&2
  exit 2
fi

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT
base_spec="$tmpdir/base-spec.json"

if ! git show "${base_commit}:openapi/spec.json" >"$base_spec" 2>/dev/null; then
  echo "ERROR: base commit ${base_commit} has no openapi/spec.json" >&2
  exit 2
fi

echo "Comparing OpenAPI spec: ${base_commit} (${BASE}) -> working tree"
if ! oasdiff breaking --fail-on WARN "$base_spec" openapi/spec.json; then
  echo "" >&2
  echo "ERROR: breaking /api/v1 contract change detected (ERR or WARN)." >&2
  echo "Use a new version prefix/migration path, or apply the 'api-breaking-change' PR label for an intentional break." >&2
  exit 1
fi
echo "OK - no breaking OpenAPI changes vs ${BASE} (${base_commit})"
