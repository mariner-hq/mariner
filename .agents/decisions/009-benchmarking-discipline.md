---
id: 009
title: "Benchmarking discipline"
area: process
date: 2026-10-04
status: policy
enforced_by: []
---

# ADR-009: Benchmarking discipline

## Rule

Every scanning / perf-sensitive task must be checked against the north
star numbers (sub-3s scan of 10k files, ~20MB idle RAM) before being
marked done. Record results in `docs/benchmarks.md`, not just in commit
messages.

## Enforcement

- Not machine-enforced — this is a binding judgment rule (`status: policy`). The strict-professor review skill checks it; there is no CI gate.
