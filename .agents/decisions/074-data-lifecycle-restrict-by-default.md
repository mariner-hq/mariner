# ADR-074: Data lifecycle -- RESTRICT by default, CASCADE exceptions, explicit retention

The schema and docs have cited "ADR-011" for two unrelated policies that
ADR-011 (*Human-in-the-loop*) does not state: foreign-key delete behaviour
and activity-feed retention. ADR-011 is about confirmation before critical
actions, so those citations are dangling. This ADR gives the data-lifecycle
policy its real home.

## Rules

- **`ON DELETE RESTRICT` is the default.** A row that owns referenced data
  does not disappear and silently orphan or erase it; deletion is an
  explicit, ordered operation.
- **CASCADE is a deliberate exception, never a default.** It is reserved for
  rows that have no identity of their own and whose lifetime is strictly
  bounded by their parent -- for example a per-user `playback_state` row or a
  `user_favorites` row. Each exception is named here as it is introduced.
- **Retention is explicit.** Append-only logs state their window and cap;
  the background prune task enforces them, not the write path. The activity
  feed keeps the newest 10,000 rows or 30 days, whichever is smaller.
- **No silent destructive deletes.** Anything that removes user-visible data
  goes through ADR-011's confirmation bar.

## Consequences

- FK policy is a decided question with one home, not folklore.
- The delete order for any RESTRICT chain must be handled explicitly by the
  caller.
