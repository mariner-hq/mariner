#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

require_file Dockerfile
require_file scripts/release.sh
grep -q -- '--bin mariner' scripts/release.sh || fail "release.sh must ship the mariner binary"
grep -q 'ffmpeg' docs/deployment.md || fail "deployment docs must cover the ffmpeg decision"
if grep -rniE 'vendored?[ _-]?ffmpeg|ffmpeg[ _-]?static' scripts Dockerfile 2>/dev/null; then
  fail "ffmpeg must never be vendored"
fi
ok "Docker + single-binary paths, ffmpeg not vendored"
