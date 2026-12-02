#!/usr/bin/env bash
# Rust test gate, nextest runner (ADR-032).
#
# cargo-nextest is the fast path: every test runs in its own process, a single
# run reports every failure (`--no-fail-fast`), and the workspace suite is
# roughly 3x faster than `cargo test` here. It is a *drop-in* for
# `scripts/verify/rust-test.sh` -- same tests, same result.
#
# The fallback is deliberate and documented: `rust-test` stays
# `cargo test --workspace`, needs no extra toolchain, and is what verify.sh
# picks when nextest is not installed. Install nextest locally with
#
#   cargo install cargo-nextest --locked
#   # or grab a prebuilt binary from https://get.nexte.st/
#
# nextest cannot run doc-tests (nextest-rs/nextest#16), so they run in a second
# step; together the two commands cover exactly what `cargo test --workspace`
# covers. Do not drop the doc-test step.
set -euo pipefail
. "$(dirname "$0")/lib.sh"

command -v cargo-nextest >/dev/null 2>&1 || {
  echo "ERROR: cargo-nextest is required for the rust-nextest gate." >&2
  echo "       Install it (cargo install cargo-nextest --locked) or use the" >&2
  echo "       cargo test fallback: scripts/verify/rust-test.sh" >&2
  exit 1
}

cargo nextest run --workspace --no-fail-fast
cargo test --workspace --doc
