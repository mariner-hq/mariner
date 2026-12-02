---
id: 082
title: "Home feed ordering policy (deterministic cold start, permanent fallback)"
area: backend
date: 2026-10-04
status: accepted
enforced_by:
  - crates/core/src/services/catalog/home_feed/home.rs
---

# ADR-082: Home feed ordering policy (deterministic cold start, permanent fallback)

## Rule

The home feed composes its rails in `HomeService::compose`
(`crates/core/src/services/catalog/home_feed/home.rs:144-281`), but the ordering is
hardcoded recency: featured is sorted by `updated_at` and each row by
`created_at`. On a fresh server — the "unconfigured" case — recency is the one
signal that carries no meaning, so the hero and rows show whatever was scanned
last. Lane 4's decide-don't-recommend ranker (MAR-135) is the long-term answer,
but it is a model, and a self-hosted server must look good on day one and keep
working on devices or installs that will never run an AI ranker. This ADR fixes
the cold start deterministically and names the seam the AI lane replaces.

- **One pure `HomeOrdering` policy.** Ordering moves behind a policy that takes
  the candidate entries plus a small context and returns the ordered,
  truncated list. The ranker is pure and unit-tested without a database
  (ADR-056); `HomeService` only fetches candidates and applies it.
- **Cold-start rank.** A candidate's score blends the normalized Mariner score
  (ADR-080) and Mariner popularity, recency (decayed), and a library-diversity
  penalty so one huge library cannot fill the hero. Art presence is still a
  hard filter applied before ranking, so the ranker only orders presentable
  content. The exact weights live with the policy and are covered by tests
  that pin ordering and diversity.
- **Deterministic and model-free.** No randomness, no clock beyond recency, no
  network, no learned state. The same library state always produces the same
  feed — the property that makes it a safe permanent fallback rather than a
  stopgap.
- **User-action rails are untouched.** Continue-watching, up-next, and
  favorites are ownership/recency lists driven by playback and account state;
  the policy orders only the *discovery* surface — today the featured hero, and
  any future top-rated/popular rail. Their gating and semantics stay exactly as
  they are.
- **Opt-out is explicit.** A per-profile preference selects the ordering
  (smart vs recency), defaulting to smart, using the existing preference
  registry (ADR-072). A self-hosted device that wants plain recency says so;
  nothing is inferred about "AI capability".
- **Replaceable, not disposable.** `HomeOrdering` is the seam MAR-135 will
  implement with the rhythm-aware ranker. When that lands it becomes one more
  policy; the deterministic ranker remains selectable as the fallback and for
  anyone who opts out.

Filling the unconfigured home screen with "most recently scanned" wastes the
one moment a new server has to look intentional, and deriving an order from a
model is the wrong tool when there is no history to learn from. A deterministic
cold-start ranker makes day one good, makes the no-AI path first-class, and
gives the AI lane a clean interface to implement instead of a rewrite.

## Enforcement

- `crates/core/src/services/catalog/home_feed/home.rs` — the tests that prove this decision.
