#!/bin/bash
# =============================================================================
# Mariner SBOM producer (ADR-104)
#
# Generates CycloneDX SBOMs for the crate workspace and packages them for a
# release. Two files matter:
#
#   dist/sbom/mariner-<VERSION>.cdx.json
#       the shipped `mariner` binary's full dependency closure -- the document
#       cosign attests to the published image.
#   dist/sbom/mariner-<VERSION>-workspace.tar.gz
#       one SBOM per workspace member (cargo-cyclonedx emits them beside each
#       Cargo.toml), for audits that need a per-crate view.
#
# plus `version.txt` and `SHA256SUMS.txt` (checksums of both files above).
#
# Usage:
#   bash scripts/sbom.sh [--version X.Y.Z] [--out-dir DIR]
#
#   --version   override the version (default: crates/mariner/Cargo.toml)
#   --out-dir   output directory (default: dist/sbom)
#
# Requires cargo-cyclonedx, pinned to the version CI uses:
#   cargo install cargo-cyclonedx --version 0.5.10 --locked
#
# Reproducibility: SOURCE_DATE_EPOCH is honoured by cargo-cyclonedx; it
# defaults to the HEAD commit time, so the primary `.cdx.json` document is
# byte-identical when regenerated from the same commit. (The per-crate tarball
# records file mtimes, so only its contents are stable.)
# =============================================================================

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# Keep in sync with the install step in .github/workflows/publish.yml.
CARGO_CYCLONEDX_VERSION="0.5.10"

# The crate whose SBOM describes the shipped artifact (the `mariner` binary
# links every workspace crate, so its closure is the whole product).
PRIMARY_CRATE="mariner"
PRIMARY_BOM="crates/${PRIMARY_CRATE}/${PRIMARY_CRATE}.cdx.json"

VERSION=""
OUT_DIR="$REPO_ROOT/dist/sbom"

usage() {
    # Print the script's own header comment (everything between the two
    # separator lines), without the shebang.
    awk '
        NR == 1 { next }
        /^# =/ { if (seen) exit; seen = 1; next }
        /^#/   { sub(/^# ?/, ""); print; next }
        !/^#/  { exit }
    ' "$0"
    exit 0
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --version) VERSION="${2:?--version needs a value}"; shift 2 ;;
        --out-dir) OUT_DIR="${2:?--out-dir needs a value}"; shift 2 ;;
        -h|--help) usage ;;
        *) echo "unknown option: $1" >&2; usage >&2 ;;
    esac
done

if [[ -z "$VERSION" ]]; then
    VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "crates/${PRIMARY_CRATE}/Cargo.toml" | head -1)"
fi
if [[ -z "$VERSION" ]]; then
    echo "ERROR: could not read the version from crates/${PRIMARY_CRATE}/Cargo.toml" >&2
    exit 1
fi

if ! command -v cargo-cyclonedx >/dev/null 2>&1; then
    echo "ERROR: cargo-cyclonedx ${CARGO_CYCLONEDX_VERSION} is not installed." >&2
    echo "  cargo install cargo-cyclonedx --version ${CARGO_CYCLONEDX_VERSION} --locked" >&2
    exit 1
fi

if ! command -v python3 >/dev/null 2>&1; then
    echo "ERROR: python3 is required to validate the generated SBOM." >&2
    exit 1
fi

# cargo-cyclonedx writes one BOM beside every workspace member's Cargo.toml.
# Those are build residue, never source: delete them even on failure (they are
# also gitignored).
cleanup() {
    find crates -name '*.cdx.json' -delete 2>/dev/null || true
}
trap cleanup EXIT

export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}"

echo "Generating CycloneDX SBOMs (source date epoch ${SOURCE_DATE_EPOCH})..."
cargo cyclonedx --format json --spec-version 1.5

if [[ ! -f "$PRIMARY_BOM" ]]; then
    echo "ERROR: cargo-cyclonedx did not produce ${PRIMARY_BOM}" >&2
    exit 1
fi

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR/workspace"

cp "$PRIMARY_BOM" "$OUT_DIR/mariner-${VERSION}.cdx.json"

# Per-crate BOMs, named `<crate-dir>__<bom-filename>` so a flat archive has no
# collisions (two crates can legitimately share a package name across dirs).
shopt -s nullglob
for bom in crates/*/*.cdx.json; do
    [[ "$bom" == "$PRIMARY_BOM" ]] && continue
    flat="$(printf '%s' "$bom" | sed 's|^crates/||; s|/|__|g')"
    cp "$bom" "$OUT_DIR/workspace/$flat"
done
shopt -u nullglob

tar -czf "$OUT_DIR/mariner-${VERSION}-workspace.tar.gz" -C "$OUT_DIR/workspace" .
rm -rf "$OUT_DIR/workspace"

printf '%s\n' "$VERSION" > "$OUT_DIR/version.txt"

(
    cd "$OUT_DIR"
    sha256sum "mariner-${VERSION}.cdx.json" "mariner-${VERSION}-workspace.tar.gz" > SHA256SUMS.txt
)

# Validate that the primary SBOM really describes the shipped binary -- a
# silently-empty or wrong-crate BOM must not reach a release.
python3 - "$OUT_DIR/mariner-${VERSION}.cdx.json" "$PRIMARY_CRATE" "$VERSION" <<'PY'
import json
import sys

path, crate, version = sys.argv[1], sys.argv[2], sys.argv[3]
with open(path, encoding="utf-8") as handle:
    bom = json.load(handle)

if bom.get("bomFormat") != "CycloneDX":
    sys.exit(f"ERROR: {path} is not a CycloneDX document")

component = bom["metadata"]["component"]
if component.get("name") != crate:
    sys.exit(f"ERROR: {path} describes {component.get('name')!r}, expected {crate!r}")
if component.get("version") != version:
    sys.exit(f"ERROR: {path} version {component.get('version')!r} != {version!r}")

print(f"SBOM ok: {crate} {version}, {len(bom.get('components', []))} components, spec {bom.get('specVersion')}")
PY

echo "Wrote:"
( cd "$OUT_DIR" && printf '  dist/sbom/%s\n' * )
