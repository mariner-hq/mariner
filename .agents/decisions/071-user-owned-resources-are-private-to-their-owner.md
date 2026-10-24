---
id: 071
title: "User-owned resources are private to their owner"
area: backend
date: 2026-10-04
status: accepted
enforced_by:
  - crates/core/src/services/social/share.rs
---

# ADR-071: User-owned resources are private to their owner

## Rule

Multi-user landed with MAR-033 (2026-08-14): collections, smart playlists,
favorites, downloads, and playback state are per-account. A per-account
resource is **private to that account**, and every by-id entry point must say
so — this ADR records the rule after it was twice missing in practice
(smart playlists, then collections).

### Rules

1. **Ownership is enforced in the service, never inferred from the route.**
   A by-id method loads the row and runs an ownership guard
   (`assert_owned` for smart playlists, `owned_collection` for collections)
   before doing anything with it. Handlers do not pre-check ownership and
   then call an unguarded method.
2. **A foreign id is the same 404 as a missing id.** A non-owner gets
   `CollectionNotFound` / `SmartPlaylistNotFound`, never 403 and never a
   distinguishable error — otherwise an id alone becomes an enumeration oracle
   (ADR-061's no-existence-leak rule, applied to ownership).
3. **Admins may manage any owner's resource** where an admin surface exists;
   the guard is `viewer.is_admin || row.owner_user_id == viewer.user_id`.
   Guest viewers (`user_id: None`) own nothing and are denied.
4. **Listings scope by owner in SQL**, not by post-filtering a global list —
   the count and the page come from one predicate (ADR-070).
5. **Owned resources do not inherit library gating from their owner.** The
   *contents* are still gated per-viewer: a collection can contain a member
   the viewer may not see, and the engine hides it (ADR-070) rather than the
   collection becoming a vector for content the grants forbid.

### Why this is worth an ADR

Both bugs were invisible to the type system: `find_by_id` returns a row, the
compiler is happy, and the row belongs to somebody else. The rule only holds
if it is a checklist item every time a user-owned table gains a by-id route,
which is why it lives here rather than in a comment.

## Enforcement

- `crates/core/src/services/social/share.rs` — the tests that prove this decision.
