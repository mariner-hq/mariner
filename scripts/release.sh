#!/bin/bash
# =============================================================================
# Mariner release pipeline
#
# Builds release binaries per target, packages versioned tarballs, smoke-tests
# the host binary (scan + serve /health + missing-ffmpeg startup path), and
# writes release notes + SHA-256 checksums.
#
# Usage:
#   bash scripts/release.sh [options]
#
# Options:
#   --version X.Y.Z   override the version (default: crates/mariner/Cargo.toml)
#   --targets "t1 t2" build only these rust targets
#                     (default: host target + the Linux musl matrix)
#   --skip-smoke      skip the host-binary smoke tests
#   --skip-notes      skip release-notes generation
#   -h, --help        show this help
#
# Prerequisites (documented in docs/packaging.md):
#   - rustup + the target's rust-std   (auto-added via `rustup target add`)
#   - musl targets need a musl C toolchain: either `musl-gcc` (Debian/Ubuntu
#     package `musl-tools`) or `cross` (Docker-based; recommended for
#     aarch64). Targets whose toolchain is missing are skipped with a warning.
#   - curl (host smoke test), sha256sum or shasum (checksums)
#
# Artifacts land in dist/ (LABEL is the Rust target with the vendor component
# dropped, e.g. x86_64-linux-gnu):
#   mariner-v<VERSION>-<LABEL>.tar.gz    (binary + LICENSE-MIT + LICENSE-APACHE
#                                         + NOTICE + README.txt)
#   mariner-v<VERSION>-<LABEL>.tar.gz.sha256
#   SHA256SUMS.txt                       (all tarballs)
#   RELEASE_NOTES.md                     (git log since the last tag)
# =============================================================================

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

VERSION=""
TARGETS=""
SKIP_SMOKE=0
SKIP_NOTES=0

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
        --targets) TARGETS="${2:?--targets needs a value}"; shift 2 ;;
        --skip-smoke) SKIP_SMOKE=1; shift ;;
        --skip-notes) SKIP_NOTES=1; shift ;;
        -h|--help) usage ;;
        *) echo "unknown option: $1" >&2; usage >&2; exit 1 ;;
    esac
done

# ── sha256 helper (Linux sha256sum / macOS shasum) ──────────────────────────
if command -v sha256sum >/dev/null 2>&1; then
    sha256() { sha256sum "$@"; }
else
    sha256() { shasum -a 256 "$@"; }
fi

# ── Resolve version (single source of truth: crates/mariner/Cargo.toml) ─────
if [ -z "$VERSION" ]; then
    VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' crates/mariner/Cargo.toml | head -1)"
fi
if [ -z "$VERSION" ]; then
    echo "ERROR: could not read version from crates/mariner/Cargo.toml" >&2
    exit 1
fi

HOST_TARGET="$(rustc -vV | sed -n 's/^host: //p')"

# Default target matrix: host + Linux musl static builds (the "musl target
# where feasible" decision).
if [ -z "$TARGETS" ]; then
    TARGETS="$HOST_TARGET"
    case "$HOST_TARGET" in
        *-linux-*) TARGETS="$TARGETS x86_64-unknown-linux-musl aarch64-unknown-linux-musl" ;;
    esac
fi

DIST_DIR="$REPO_ROOT/dist"
mkdir -p "$DIST_DIR"

echo "=== Mariner release pipeline ==="
echo "  version:      $VERSION"
echo "  host target:  $HOST_TARGET"
echo "  targets:      $TARGETS"
echo "  dist dir:     $DIST_DIR"
echo ""

# ── Build one target ─────────────────────────────────────────────────────────
build_target() {
    local target="$1"

    if [ "$target" != "$HOST_TARGET" ]; then
        if ! rustup target add "$target" >/dev/null 2>&1; then
            echo "  WARN  cannot install rust target '$target' — skipping"
            return 1
        fi
    fi

    case "$target" in
        *-musl)
            # Static musl needs a C toolchain for bundled SQLite. Prefer
            # `cross` (Docker-based, no host toolchain needed), else musl-gcc.
            if command -v cross >/dev/null 2>&1; then
                echo "  using 'cross' (Docker-based) for $target"
                cross build --release --target "$target" --bin mariner
            elif command -v musl-gcc >/dev/null 2>&1; then
                echo "  building $target directly (musl-gcc found)"
                cargo build --release --target "$target" --bin mariner
            else
                echo "  SKIP  $target: no musl C toolchain. Install musl-tools"
                echo "        (Debian/Ubuntu) or 'cargo install cross' (Docker)."
                return 1
            fi
            ;;
        *)
            cargo build --release --target "$target" --bin mariner
            ;;
    esac
    echo "  built target/$target/release/mariner"
}

# Artifact labels drop the Rust vendor component ("unknown") so release files
# are named mariner-v0.4.0-x86_64-linux-gnu.tar.gz instead of ...-unknown-....
artifact_label() {
    printf '%s\n' "$1" | sed 's/-unknown-/-/g'
}

# ── Package one target into a versioned tarball ──────────────────────────────
package_target() {
    local target="$1"
    local label
    label="$(artifact_label "$target")"
    local bin="target/$target/release/mariner"
    if [ ! -x "$bin" ]; then
        echo "  SKIP  packaging: $bin missing"
        return 1
    fi

    local stage="$DIST_DIR/stage/mariner-v$VERSION-$label"
    rm -rf "$DIST_DIR/stage"
    mkdir -p "$stage"

    cp "$bin" "$stage/mariner"
    # Licenses travel with every artifact (MIT OR Apache-2.0).
    cp LICENSE-MIT LICENSE-APACHE "$stage/"
    # Provider attribution travels with the artifact too.
    cp NOTICE "$stage/"
    # Built web UI: extracted next to the binary as ./web/dist so
    # `./mariner` serves it at / without further setup.
    mkdir -p "$stage/web/dist"
    cp -r web/dist/* "$stage/web/dist/"
    # The OpenAPI contract (ADR-028) — machine-readable API surface.
    cp openapi/spec.json "$stage/"
    cat > "$stage/README.txt" <<EOF
Mariner v$VERSION — $label

Self-hosted media server. Single-binary distribution.

REQUIRED: ffmpeg and ffprobe must be installed separately and be on PATH —
they are deliberately NOT bundled (a GPL ffmpeg build would be incompatible
with Mariner's MIT/Apache-2.0 dual license). The server refuses to start
without them. Install guide: https://ffmpeg.org/download.html

Run:  ./mariner [path-to-mariner.toml]
Web UI: built-in at http://localhost:7797/ (login with your Mariner account).
API spec: openapi/spec.json in this archive (served live at /api/v1/openapi.json).
Config via MARINER_* env vars or a mariner.toml — see the docs in the repo.

License: MIT OR Apache-2.0 (see LICENSE-MIT, LICENSE-APACHE).
Third-party attribution: see NOTICE.
EOF

    local tarball="$DIST_DIR/mariner-v$VERSION-$label.tar.gz"
    tar -C "$DIST_DIR/stage" -czf "$tarball" "$(basename "$stage")"
    rm -rf "$DIST_DIR/stage"
    echo "  packaged $(basename "$tarball")"
}

# ── Smoke tests (host binary only — you can only run a binary for the host) ─

# Pick a random high port that nothing is currently listening on (bash
# /dev/tcp connect probe; connection-refused means free). Re-rolls up to 10
# times to dodge collisions with other processes.
pick_port() {
    local port=""
    for ((i = 0; i < 10; i++)); do
        port=$(( (RANDOM % 20000) + 20000 ))
        if ! (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null; then
            echo "$port"
            return 0
        fi
    done
    echo "$port" # last attempt — the health poll will surface a real collision
}

smoke_serve() {
    local bin="$1" work="$2"
    local port
    port="$(pick_port)"
    local cfg="$work/mariner.toml"
    cat > "$cfg" <<EOF
[server]
bind_address = "127.0.0.1"
port = $port

[database]
path = "$work/mariner.db"
EOF

    # The packaged tarball places the built SPA at ./web/dist next
    # to the binary — mirror that so the smoke test covers the real layout.
    mkdir -p "$work/web/dist"
    cp -r web/dist/* "$work/web/dist/"

    # Startup only checks that ffmpeg/ffprobe resolve on PATH; these stubs let
    # the serve smoke run on runners without a system ffmpeg. The missing-tool
    # path is exercised separately with an empty PATH directory.
    mkdir -p "$work/bin"
    for tool in ffmpeg ffprobe; do
        cat > "$work/bin/$tool" <<'EOF'
#!/bin/sh
exit 0
EOF
        chmod +x "$work/bin/$tool"
    done

    # exec the server so $! is the server PID on every shell (including macOS bash).
    (
        cd "$work" || exit 1
        export PATH="$work/bin:$PATH"
        exec "$bin" "$cfg"
    ) >"$work/serve.log" 2>&1 &
    local pid=$!
    local body=""
    for ((i = 0; i < 40; i++)); do
        body="$(curl -fsS "http://127.0.0.1:$port/api/v1/health" 2>/dev/null || true)"
        [ -n "$body" ] && break
        sleep 0.25
    done

    local spa
    spa="$(curl -fsS "http://127.0.0.1:$port/" 2>/dev/null || true)"

    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true

    if [ "$body" != '{"status":"ok"}' ]; then
        echo "  FAIL  health check returned: ${body:-<no response>}"
        sed -n '1,20p' "$work/serve.log"
        return 1
    fi
    echo "  OK    serve /api/v1/health -> $body"
    if [[ "$spa" != *'<div id="root"></div>'* ]]; then
        echo "  FAIL  / did not serve the SPA index.html: ${spa:-<no response>}"
        sed -n '1,20p' "$work/serve.log"
        return 1
    fi
    echo "  OK    serve / -> SPA index.html"
}

smoke_missing_ffmpeg() {
    local bin="$1" work="$2"
    mkdir -p "$work/nobin"
    local out="$work/missing-ffmpeg.log"
    local rc=0
    (cd "$work" && PATH="$work/nobin" "$bin" "$work/mariner.toml") >"$out" 2>&1 || rc=$?

    if [ "$rc" -eq 0 ]; then
        echo "  FAIL  server started with ffmpeg/ffprobe absent from PATH"
        sed -n '1,20p' "$out"
        return 1
    fi
    grep -qi 'ffmpeg' "$out" || {
        echo "  FAIL  missing-ffmpeg message does not mention ffmpeg"
        cat "$out"; return 1
    }
    grep -qi 'not found' "$out" || {
        echo "  FAIL  missing-ffmpeg message does not say 'not found'"
        cat "$out"; return 1
    }
    echo "  OK    missing ffmpeg -> clean plain-language error (exit $rc)"
}

smoke_scan() {
    local work="$1"
    echo "  building mariner-bench (release) for the scan smoke test..."
    cargo build --release --bin mariner-bench --target "$HOST_TARGET" >/dev/null
    local bench="target/$HOST_TARGET/release/mariner-bench"

    # Scanner only walks the tree (probing lives in enrichment) — dummy files
    # are enough to exercise the release-profile scan end to end.
    mkdir -p "$work/fixture"
    : > "$work/fixture/movie_one.mkv"
    : > "$work/fixture/movie_two.mkv"

    local out="$work/scan.log"
    "$bench" -m "$work/fixture" -d "$work/bench.db" >"$out" 2>&1

    grep -q 'Files inserted' "$out" || {
        echo "  FAIL  scan produced no report"
        tail -20 "$out"; return 1
    }
    local inserted
    inserted="$(sed -n 's/.*Files inserted:[[:space:]]*\([0-9]*\).*/\1/p' "$out" | head -1)"
    if [ "${inserted:-0}" -lt 1 ]; then
        echo "  FAIL  expected >=1 inserted file, got '${inserted:-none}'"
        tail -20 "$out"; return 1
    fi
    echo "  OK    release-profile scan inserted $inserted fixture file(s)"
}

smoke_backup_restore() {
    local bin="$1"
    bash "$REPO_ROOT/scripts/backup-restore-drill.sh" --binary "$bin" || {
        echo "  FAIL  backup create -> restore verification failed"
        return 1
    }
    echo "  OK    backup create -> restore verification"
}

smoke_host() {
    local bin="$REPO_ROOT/target/$HOST_TARGET/release/mariner"
    if [ ! -x "$bin" ]; then
        echo "  SKIP  smoke tests: host binary missing"
        return 1
    fi
    local work
    work="$(mktemp -d)"
    trap 'rm -rf "$work"' RETURN
    echo "── Smoke tests (host: $HOST_TARGET)"
    local failed=0
    smoke_serve "$bin" "$work" || failed=1
    smoke_backup_restore "$bin" || failed=1
    smoke_missing_ffmpeg "$bin" "$work" || failed=1
    smoke_scan "$work" || failed=1
    return "$failed"
}

# ── Release notes (git log since the last tag; the roadmap/changelog data
#    source will replace it when it lands) ────────────────────────────────────
generate_release_notes() {
    local out="$DIST_DIR/RELEASE_NOTES.md"
    local since=""
    since="$(git --no-pager tag --sort=-creatordate 2>/dev/null | head -1 || true)"

    {
        echo "# Mariner v$VERSION — Release Notes"
        echo ""
        if [ -n "$since" ]; then
            echo "Commits since $since:"
            git --no-pager log --oneline "$since..HEAD"
        else
            echo "Commits (no prior tags yet):"
            git --no-pager log --oneline -20
        fi
        echo ""
    } > "$out"
    echo "  wrote RELEASE_NOTES.md"
}

generate_checksums() {
    local tarballs=("$DIST_DIR"/mariner-v*.tar.gz)
    if [ ! -e "${tarballs[0]:-}" ]; then
        echo "  WARN  no tarballs to checksum"
        return 0
    fi
    (cd "$DIST_DIR" && sha256 mariner-v*.tar.gz > SHA256SUMS.txt)
    for f in "${tarballs[@]}"; do
        (cd "$DIST_DIR" && sha256 "$(basename "$f")" > "$(basename "$f").sha256")
    done
    echo "  wrote SHA256SUMS.txt + per-artifact .sha256"
}

# ── Main ─────────────────────────────────────────────────────────────────────

# Regenerate the OpenAPI spec from a fresh build (safety net — the
# checked-in openapi/spec.json must match the binary exactly, ADR-028), then
# build the web UI into web/dist for packaging.
echo "── Regenerating OpenAPI spec"
bash bin/gen-openapi.sh

echo "── Building web UI"
( cd web && pnpm install --frozen-lockfile && pnpm run build )

built=0
for target in $TARGETS; do
    echo "── $target"
    if build_target "$target"; then
        if package_target "$target"; then
            built=$((built + 1))
        else
            echo "  WARN  packaging failed for $target"
        fi
    fi
    echo ""
done

if [ "$built" -eq 0 ]; then
    echo "ERROR: no targets were built — nothing to release." >&2
    exit 1
fi

if [ "$SKIP_SMOKE" -eq 0 ] && [[ " $TARGETS " == *" $HOST_TARGET "* ]]; then
    smoke_host || {
        echo "ERROR: smoke tests failed — release aborted." >&2
        exit 1
    }
    echo ""
else
    echo "── Skipping smoke tests (--skip-smoke, or host target not built)"
fi

[ "$SKIP_NOTES" -eq 0 ] && generate_release_notes
generate_checksums

echo ""
echo "=== Release artifacts in $DIST_DIR ==="
ls -la "$DIST_DIR"
echo ""
echo "Verify checksums with:"
echo "  (cd $DIST_DIR && sha256sum -c SHA256SUMS.txt)"
echo ""
