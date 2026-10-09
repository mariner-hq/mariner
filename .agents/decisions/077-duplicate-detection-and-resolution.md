# ADR-077: Duplicate detection is identity-first; resolutions persist and are undoable

Duplicate detection v1 compared only `(size, duration_seconds)`, which both
misses same-title files encoded differently and cannot be resolved durably —
"keep" was component state that evaporated on reload. This ADR fixes both.

## Rules

- **Detection is identity-first**, in tiers:
  1. same `(provider, provider_id)` (same title, any encode);
  2. same sampled `file_hash` (a copied/moved identical file);
  3. same `(size, duration_seconds)` as a last resort for unenriched rows.
  Each group names the tier it was formed by.
- **The `file_hash` is the existing sampled subtitle hash** (size + first/last
  64 KiB), reused rather than adding a full-file digest. It is intentionally
  not a re-encode detector; identity is for that. The pure function lives in a
  leaf crate so probe and providers can both call it (ADR-021).
- **One resolution action, persisted.** A duplicate group is resolved by a
  `duplicate_resolutions` row keyed by a stable canonical `group_key`:
  acknowledge (keep both) or remove selected members. Resolved groups leave
  the queue and do not return on rescan.
- **Removal is database-only.** Resolving with "remove" deletes the item's DB
  rows and server caches through the existing `ItemService::delete`; the file
  on disk is never touched. Bit-perfect file deletion is a separate decision.
- **Resolutions are undoable.** A subtle, collapsed "Resolved" list lets an
  admin revert a resolution, which restores the group to the queue.

## Consequences

- A content hash column joins `media_items`; probe writes it, and unprobed
  rows fall through to the size/duration tier.
- The duplicate capability is its own service (`ops/duplicates.rs`); detection
  stays out of unrelated health code.
