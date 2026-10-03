# ADR-009: Benchmarking discipline
Every scanning / perf-sensitive task must be checked against the north
star numbers (sub-3s scan of 10k files, ~20MB idle RAM) before being
marked done. Record results in `docs/benchmarks.md`, not just in commit
messages.
