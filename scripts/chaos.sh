#!/usr/bin/env bash
# R5 chaos/failure-injection harness — manual or scheduled runner.
#
# Deliberately NOT part of scripts/verify.sh or PR CI: the scenarios are
# `#[ignore]`d and this script opts in explicitly. See docs/chaos.md for the
# matrix, the run policy, and the faults that still need FUSE/hardware.
set -euo pipefail
cd "$(dirname "$0")/.."

exec cargo test -p mariner-chaos --test scenarios -- \
  --ignored --test-threads=1 --nocapture
