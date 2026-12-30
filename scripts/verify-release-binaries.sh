#!/usr/bin/env bash
# Run from the merged binary download directory, before signing any tarball.
set -euo pipefail

checksum=(sha256sum)
if ! command -v sha256sum >/dev/null 2>&1; then
  checksum=(shasum -a 256)
fi

for file in "$@"; do
  # A valid sidecar for another artifact must not satisfy this check.
  "${checksum[@]}" "$file" | diff -u "$file.sha256" -
done
cat "${@/%/.sha256}" > SHA256SUMS.txt
"${checksum[@]}" -c SHA256SUMS.txt
