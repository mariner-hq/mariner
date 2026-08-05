#!/bin/bash
# Regenerate openapi/spec.json from the binary's compile-time OpenAPI constant.
#
# Run after any backend change that adds/modifies routes, DTOs, or error
# variants. The generated spec is checked into git — web/ consumes it to
# regenerate its TypeScript API client (cd web && pnpm run codegen).
set -euo pipefail

cd "$(dirname "$0")/.."

cargo run --bin mariner -- --dump-openapi > openapi/spec.json

echo "openapi/spec.json updated"
