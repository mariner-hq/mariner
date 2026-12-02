---
id: 000
title: "Toolchain convention"
status: accepted
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-000.sh
---

# ADR-000: Toolchain convention

## Rule

Cargo only, stable channel. No nightly features without a new ADR.
Run `cargo fmt --all` before every commit.

The workspace is on **Rust edition 2024**: `edition = "2024"` is declared once
in `[workspace.package]` and every crate inherits it with
`edition.workspace = true`, so the language version cannot drift per-crate
(amended 2026-11-29). A new edition is a workspace-wide change: migrate with
`cargo fix --edition --workspace --all-targets` and keep the tree warning-free
under `-D warnings`.

## Enforcement

- `scripts/adr/guards/adr-000.sh` — enforces this decision (stable channel, no
  nightly gates, edition 2024 inherited by every crate).
