# Architecture decisions (ADR series)

Read the founding premise first, then ADR-011 (*Human-in-the-loop*), ADR-012 (*Documentation*), then the ADRs whose **Area** matches the task, plus any ADR named in the task description.

| ADR | Title | Area | Notes |
|---|---|---|---|
| [founding premise](founding-premise.md) | Mariner is a WIP — quality and architecture above all | process | governing premise |
| [ADR-000](000-toolchain-convention.md) | Toolchain convention | process |  |
| [ADR-001](001-workspace-structure.md) | Workspace structure | backend | Amended (2026-09-02, 2026-10-03) |
| [ADR-002](002-web-framework-axum.md) | Web framework -- Axum | backend |  |
| [ADR-003](003-database-sqlite-via-sqlx.md) | Database -- SQLite via sqlx | backend |  |
| [ADR-004](004-direct-play-first-scope.md) | Direct-play-first scope | backend |  |
| [ADR-005](005-metadata-providers-as-a-pluggable-interface.md) | Metadata providers as a pluggable interface | backend |  |
| [ADR-006](006-error-handling.md) | Error handling | backend | Amended (2026-10-03) |
| [ADR-007](007-licensing-dual-mit-apache-2-0.md) | Licensing -- dual MIT / Apache-2.0 | release |  |
| [ADR-008](008-donations-not-paywalls.md) | Donations, not paywalls | process |  |
| [ADR-009](009-benchmarking-discipline.md) | Benchmarking discipline | process |  |
| [ADR-010](010-model-provider.md) | Model provider | process |  |
| [ADR-011](011-human-in-the-loop.md) | Human-in-the-loop | process | Amended (2026-10-03) |
| [ADR-012](012-documentation.md) | Documentation | docs | Amended (2026-08-16, 2026-10-03) |
| [ADR-013](013-testing-is-mandatory.md) | Testing is mandatory | process |  |
| [ADR-014](014-repository-pattern-on-top-of-sqlx.md) | Repository pattern on top of sqlx | backend | Amended (2026-10-03) |
| [ADR-015](015-maintaining-config-integrity.md) | Maintaining config integrity | backend |  |
| [ADR-016](016-blocking-work-in-async-handlers.md) | Blocking work in async handlers | backend |  |
| [ADR-017](017-response-dtos-live-in-dedicated-dto-modules.md) | Response DTOs live in dedicated `dto` modules | api |  |
| [ADR-018](018-cross-crate-test-infrastructure-via-test-utils.md) | Cross-crate test infrastructure via `test-utils` feature | process | Amended (2026-08-17, 2026-10-03) |
| [ADR-019](019-response-dtos-have-constructors-not-manual-struct.md) | Response DTOs have constructors, not manual struct literals in handlers | api |  |
| [ADR-020](020-prefer-cohesive-parameter-objects-over-long.md) | Prefer cohesive parameter objects over long parameter lists | backend |  |
| [ADR-021](021-dependency-direction.md) | Dependency direction | process | Amended (2026-10-03) |
| [ADR-022](022-business-logic-belongs-in-services.md) | Business logic belongs in services | backend |  |
| [ADR-023](023-module-encapsulation.md) | Module encapsulation | backend | Amended (2026-10-03) |
| [ADR-024](024-domain-specific-types-over-primitives.md) | Domain-specific types over primitives | backend |  |
| [ADR-025](025-domain-events-for-side-effects.md) | Domain events for side effects | backend |  |
| [ADR-026](026-constructors-represent-invariants.md) | Constructors represent invariants | backend |  |
| [ADR-027](027-services-own-one-business-capability.md) | Services own one business capability | backend |  |
| [ADR-028](028-api-documentation-integrity.md) | API documentation integrity | docs |  |
| [ADR-029](029-release-packaging-two-deliberate-distribution-paths.md) | Release & packaging -- two deliberate distribution paths | release |  |
| [ADR-030](030-uuid-identifiers-everywhere.md) | UUID identifiers everywhere | backend | Amended (2026-09-02, 2026-10-03) |
| [ADR-031](031-web-ui-react-spa-with-generated-api-types.md) | Web UI --- React SPA with generated API types | frontend |  |
| [ADR-032](032-monorepo-verification-is-change-scoped.md) | Monorepo verification is change-scoped | process |  |

## React Architecture

| ADR | Title | Area | Notes |
|---|---|---|---|
| [ADR-033](033-components-have-clear-responsibilities.md) | Components have clear responsibilities | frontend |  |
| [ADR-034](034-pages-coordinate-components-present.md) | Pages coordinate; components present | frontend |  |
| [ADR-035](035-composition-over-configuration.md) | Composition over configuration | frontend |  |
| [ADR-036](036-props-are-intentional-apis.md) | Props are intentional APIs | frontend |  |
| [ADR-037](037-hooks-encapsulate-reusable-react-behavior.md) | Hooks encapsulate reusable React behavior | frontend |  |
| [ADR-038](038-server-state-and-client-state-are-different.md) | Server state and client state are different | frontend |  |
| [ADR-039](039-state-lives-at-the-narrowest-useful-scope.md) | State lives at the narrowest useful scope | frontend |  |
| [ADR-040](040-url-state-belongs-in-the-router.md) | URL state belongs in the router | frontend |  |
| [ADR-041](041-derived-state-is-calculated-not-synchronized.md) | Derived state is calculated, not synchronized | frontend |  |
| [ADR-042](042-useeffect-is-for-external-synchronization.md) | useEffect is for external synchronization | frontend |  |
| [ADR-043](043-user-intent-is-handled-by-events.md) | User intent is handled by events | frontend |  |
| [ADR-044](044-api-access-has-an-explicit-boundary.md) | API access has an explicit boundary | frontend |  |
| [ADR-045](045-generated-api-types-are-the-source-of-truth.md) | Generated API types are the source of truth | frontend |  |
| [ADR-046](046-query-keys-and-server-state-behavior-are-centralized.md) | Query keys and server-state behavior are centralized | frontend |  |
| [ADR-047](047-async-ui-states-are-explicit.md) | Async UI states are explicit | frontend |  |
| [ADR-048](048-forms-have-explicit-ownership-and-validation.md) | Forms have explicit ownership and validation | frontend |  |
| [ADR-049](049-accessibility-is-part-of-completion.md) | Accessibility is part of completion | frontend |  |
| [ADR-050](050-styling-follows-the-design-system.md) | Styling follows the design system | frontend |  |
| [ADR-051](051-user-facing-strings-have-a-single-boundary.md) | User-facing strings have a single boundary | frontend |  |
| [ADR-052](052-performance-is-evidence-driven.md) | Performance is evidence-driven | frontend |  |
| [ADR-053](053-stable-identity-for-list-keys.md) | Stable identity for list keys | frontend |  |
| [ADR-054](054-async-operations-must-be-lifecycle-safe.md) | Async operations must be lifecycle-safe | frontend |  |

## Testing & Production Quality

| ADR | Title | Area | Notes |
|---|---|---|---|
| [ADR-055](055-test-behavior-not-implementation.md) | Test behavior, not implementation | frontend |  |
| [ADR-056](056-business-logic-is-testable-without-react.md) | Business logic is testable without React | frontend |  |
| [ADR-057](057-runtime-validation-at-trust-boundaries.md) | Runtime validation at trust boundaries | frontend |  |
| [ADR-058](058-side-effects-have-explicit-ownership.md) | Side effects have explicit ownership | frontend |  |
| [ADR-059](059-shared-abstractions-must-earn-their-existence.md) | Shared abstractions must earn their existence | process |  |
| [ADR-060](060-design-system-primitives-stay-domain-agnostic.md) | Design-system primitives stay domain-agnostic | frontend |  |
| [ADR-061](061-security-is-enforced-server-side.md) | Security is enforced server-side | backend |  |
| [ADR-062](062-dependencies-require-justification.md) | Dependencies require justification | process |  |
| [ADR-063](063-production-readiness-is-behavior-based.md) | Production readiness is behavior-based | process |  |
| [ADR-064](064-keep-react-boring.md) | Keep React boring | frontend |  |
| [ADR-065](065-large-features-live-in-feature-folders.md) | Large features live in feature folders | frontend |  |
| [ADR-066](066-libraryitem-browse-surfaces-return-structured.md) | `LibraryItem` — browse surfaces return structured, tagged entries | backend | Amended (2026-09-11) |
| [ADR-067](067-multiprovider-ids-no-waste-multi-source-enrichment.md) | Multiprovider IDs & no-waste multi-source enrichment | backend | Amended (2026-08-29) |
| [ADR-068](068-artwork-variants-first-class-local-image-cache.md) | Artwork variants + first-class local image cache | backend | Amended (2026-10-03) |
| [ADR-069](069-playback-serving-three-way-plan-remux-cache-hls.md) | Playback serving — three-way plan, remux cache, HLS session lifecycle, audio passthrough & output codec | backend |  |
| [ADR-070](070-one-compound-browse-query-engine-behind-every.md) | One compound browse-query engine behind every listing | backend |  |
| [ADR-071](071-user-owned-resources-are-private-to-their-owner.md) | User-owned resources are private to their owner | backend |  |
| [ADR-072](072-profiles-own-viewer-persona-and-preferences.md) | Profiles own viewer persona and preferences | backend | Amended (2026-10-03) |
| [ADR-073](073-workspace-crate-boundaries.md) | Workspace crate boundaries | backend |  |
| [ADR-074](074-data-lifecycle-restrict-by-default.md) | Data lifecycle -- RESTRICT by default, CASCADE exceptions, explicit retention | backend |  |
| [ADR-075](075-code-organisation-boundaries-decomposition-grouping.md) | Code organisation -- boundaries, decomposition, grouping | process | central; umbrella over ADR-073 |
| [ADR-076](076-onboarding-state-is-account-scoped.md) | Onboarding state is account-scoped and the tour is self-contained | frontend | builds on ADR-072 |
| [ADR-077](077-client-devices-are-browser-installations.md) | Client devices are browser installations, not physical machines | backend |  |
| [ADR-078](078-personas-are-declarative-shell-variants.md) | Personas are declarative shell variants, not forked components | frontend |  |
| [ADR-079](079-one-generic-background-job-scheduler.md) | One generic background-job scheduler | backend |  |
| [ADR-080](080-cross-provider-score-normalization-mariner-score.md) | Cross-provider score normalization and the Mariner score | backend |  |
| [ADR-081](081-local-fulltext-search-fts5-fuzzy-fallback.md) | Local full-text search — SQLite FTS5 with a fuzzy fallback | backend |  |
| [ADR-082](082-home-feed-ordering-policy.md) | Home feed ordering policy (deterministic cold start, permanent fallback) | backend |  |
| [ADR-083](083-items-without-usable-metadata-are-hidden.md) | Items without usable metadata are hidden from user-facing listings | backend |  |
| [ADR-084](084-duplicate-detection-and-resolution.md) | Duplicate detection is identity-first; resolutions persist and are undoable | backend |  |
| [ADR-085](085-guest-share-scopes-and-token-bound-hls.md) | Guest share scopes and token-bound HLS sessions | backend |  |
| [ADR-086](086-share-invite-qr-uses-a-client-side-encoder.md) | The share invite QR uses a client-side encoder | frontend |  |
