---
id: 003
title: "Database -- SQLite via sqlx"
status: accepted
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-003.sh
---

# ADR-003: Database -- SQLite via sqlx

## Rule

- Metadata store: SQLite (single-file, matches the single-binary /
  low-footprint goal)
- Query layer: sqlx, compile-time checked queries where the query is static
- Migrations: sqlx-cli migrations in `migrations/`, applied on startup
- No ORM (Diesel, SeaORM) -- sqlx's macro-checked raw SQL keeps `core`
  lightweight and avoids introducing a second query DSL

## Enforcement

- `scripts/adr/guards/adr-003.sh` — enforces this decision.
