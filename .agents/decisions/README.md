# Architecture decisions (ADR series)

Read the founding premise first, then ADR-012 (*Documentation*), then the ADRs whose **Area** matches the task, plus any ADR named in the task description. ADRs with `status: policy` are binding judgment rules but are not machine-enforced.

The table below is generated from the ADRs' front-matter by `python3 scripts/adr/adr.py index --write`; never edit it by hand.

| ADR | Title | Area | Status | Enforcement |
|---|---|---|---|---|
| [founding premise](founding-premise.md) | Mariner is pre-1.0: quality, architecture and no breaking changes | process | accepted | `premise.sh` |
| [ADR-000](000-toolchain-convention.md) | Toolchain convention | process | accepted | `adr-000.sh` |
| [ADR-001](001-workspace-structure.md) | Workspace structure | backend | amended | `adr-001.sh` |
| [ADR-002](002-web-framework-axum.md) | Web framework -- Axum | backend | accepted | `adr-002.sh` |
| [ADR-003](003-database-sqlite-via-sqlx.md) | Database -- SQLite via sqlx | backend | amended | `adr-003.sh`, `sqlx-offline.sh` |
| [ADR-004](004-direct-play-first-scope.md) | Direct-play-first scope | backend | policy | policy (not machine-enforced) |
| [ADR-005](005-metadata-providers-as-a-pluggable-interface.md) | Metadata providers as a pluggable interface | backend | amended | `adr-005.sh` |
| [ADR-006](006-error-handling.md) | Error handling | backend | amended | `adr-006.sh` |
| [ADR-007](007-licensing-dual-mit-apache-2-0.md) | Licensing -- dual MIT / Apache-2.0 | release | accepted | `adr-007.sh` |
| [ADR-008](008-donations-not-paywalls.md) | Donations, not paywalls | process | accepted | `adr-008.sh` |
| [ADR-009](009-benchmarking-discipline.md) | Benchmarking discipline | process | policy | policy (not machine-enforced) |
| [ADR-010](010-model-provider.md) | Model provider | process | policy | policy (not machine-enforced) |
| [ADR-011](011-human-in-the-loop.md) | Human-in-the-loop | process | policy | policy (not machine-enforced) |
| [ADR-012](012-documentation.md) | Documentation | docs | amended | `adr-012.sh` |
| [ADR-013](013-testing-is-mandatory.md) | Testing is mandatory | process | amended | `adr-013.sh` |
| [ADR-014](014-repository-pattern-on-top-of-sqlx.md) | Repository pattern on top of sqlx | backend | amended | `adr-014.sh` |
| [ADR-015](015-maintaining-config-integrity.md) | Maintaining config integrity | backend | accepted | `adr-015.sh` |
| [ADR-016](016-blocking-work-in-async-handlers.md) | Blocking work in async handlers | backend | accepted | `adr-016.sh` |
| [ADR-017](017-response-dtos-live-in-dedicated-dto-modules.md) | Response DTOs live in dedicated `dto` modules | api | accepted | `adr-017.sh` |
| [ADR-018](018-cross-crate-test-infrastructure-via-test-utils.md) | Cross-crate test infrastructure via `test-utils` feature | process | amended | `adr-018.sh` |
| [ADR-019](019-response-dtos-have-constructors-not-manual-struct.md) | Response DTOs have constructors, not manual struct literals in handlers | api | accepted | `adr-019.sh` |
| [ADR-020](020-prefer-cohesive-parameter-objects-over-long.md) | Prefer cohesive parameter objects over long parameter lists | backend | policy | policy (not machine-enforced) |
| [ADR-021](021-dependency-direction.md) | Dependency direction | process | amended | `adr-021.sh` |
| [ADR-022](022-business-logic-belongs-in-services.md) | Business logic belongs in services | backend | accepted | `adr-022.sh` |
| [ADR-023](023-module-encapsulation.md) | Module encapsulation | backend | policy | policy (not machine-enforced) |
| [ADR-024](024-domain-specific-types-over-primitives.md) | Domain-specific types over primitives | backend | policy | policy (not machine-enforced) |
| [ADR-025](025-domain-events-for-side-effects.md) | Domain events for side effects | backend | policy | policy (not machine-enforced) |
| [ADR-026](026-constructors-represent-invariants.md) | Constructors represent invariants | backend | policy | policy (not machine-enforced) |
| [ADR-027](027-services-own-one-business-capability.md) | Services own one business capability | backend | policy | policy (not machine-enforced) |
| [ADR-028](028-api-documentation-integrity.md) | API documentation integrity | docs | accepted | `openapi-drift.sh`, `adr-028.sh` |
| [ADR-029](029-release-packaging-two-deliberate-distribution-paths.md) | Release & packaging -- two deliberate distribution paths | release | amended | `adr-029.sh` |
| [ADR-030](030-uuid-identifiers-everywhere.md) | UUID identifiers everywhere | backend | amended | `adr-030.sh` |
| [ADR-031](031-web-ui-react-spa-with-generated-api-types.md) | Web UI --- React SPA with generated API types | frontend | amended | `openapi-drift.sh`, `adr-031.sh` |
| [ADR-032](032-monorepo-verification-is-change-scoped.md) | Monorepo verification is change-scoped | process | amended | `adr-032.sh` |
| [ADR-033](033-components-have-clear-responsibilities.md) | Components have clear responsibilities | frontend | accepted | `adr-033.sh` |
| [ADR-034](034-pages-coordinate-components-present.md) | Pages coordinate; components present | frontend | accepted | `adr-034.sh` |
| [ADR-035](035-composition-over-configuration.md) | Composition over configuration | frontend | policy | policy (not machine-enforced) |
| [ADR-036](036-props-are-intentional-apis.md) | Props are intentional APIs | frontend | policy | policy (not machine-enforced) |
| [ADR-037](037-hooks-encapsulate-reusable-react-behavior.md) | Hooks encapsulate reusable React behavior | frontend | policy | policy (not machine-enforced) |
| [ADR-038](038-server-state-and-client-state-are-different.md) | Server state and client state are different | frontend | policy | policy (not machine-enforced) |
| [ADR-039](039-state-lives-at-the-narrowest-useful-scope.md) | State lives at the narrowest useful scope | frontend | policy | policy (not machine-enforced) |
| [ADR-040](040-url-state-belongs-in-the-router.md) | URL state belongs in the router | frontend | policy | policy (not machine-enforced) |
| [ADR-041](041-derived-state-is-calculated-not-synchronized.md) | Derived state is calculated, not synchronized | frontend | policy | policy (not machine-enforced) |
| [ADR-042](042-useeffect-is-for-external-synchronization.md) | useEffect is for external synchronization | frontend | policy | policy (not machine-enforced) |
| [ADR-043](043-user-intent-is-handled-by-events.md) | User intent is handled by events | frontend | policy | policy (not machine-enforced) |
| [ADR-044](044-api-access-has-an-explicit-boundary.md) | API access has an explicit boundary | frontend | accepted | `adr-044.sh` |
| [ADR-045](045-generated-api-types-are-the-source-of-truth.md) | Generated API types are the source of truth | frontend | accepted | `openapi-drift.sh`, `adr-045.sh` |
| [ADR-046](046-query-keys-and-server-state-behavior-are-centralized.md) | Query keys and server-state behavior are centralized | frontend | accepted | `adr-046.sh` |
| [ADR-047](047-async-ui-states-are-explicit.md) | Async UI states are explicit | frontend | policy | policy (not machine-enforced) |
| [ADR-048](048-forms-have-explicit-ownership-and-validation.md) | Forms have explicit ownership and validation | frontend | policy | policy (not machine-enforced) |
| [ADR-049](049-accessibility-is-part-of-completion.md) | Accessibility is part of completion | frontend | accepted | `adr-049.sh` |
| [ADR-050](050-styling-follows-the-design-system.md) | Styling follows the design system | frontend | accepted | `adr-050.sh` |
| [ADR-051](051-user-facing-strings-have-a-single-boundary.md) | User-facing strings have a single boundary | frontend | amended | `adr-051.sh` |
| [ADR-052](052-performance-is-evidence-driven.md) | Performance is evidence-driven | frontend | policy | policy (not machine-enforced) |
| [ADR-053](053-stable-identity-for-list-keys.md) | Stable identity for list keys | frontend | accepted | `adr-053.sh` |
| [ADR-054](054-async-operations-must-be-lifecycle-safe.md) | Async operations must be lifecycle-safe | frontend | policy | policy (not machine-enforced) |
| [ADR-055](055-test-behavior-not-implementation.md) | Test behavior, not implementation | frontend | policy | policy (not machine-enforced) |
| [ADR-056](056-business-logic-is-testable-without-react.md) | Business logic is testable without React | frontend | policy | policy (not machine-enforced) |
| [ADR-057](057-runtime-validation-at-trust-boundaries.md) | Runtime validation at trust boundaries | frontend | policy | policy (not machine-enforced) |
| [ADR-058](058-side-effects-have-explicit-ownership.md) | Side effects have explicit ownership | frontend | policy | policy (not machine-enforced) |
| [ADR-059](059-shared-abstractions-must-earn-their-existence.md) | Shared abstractions must earn their existence | process | policy | policy (not machine-enforced) |
| [ADR-060](060-design-system-primitives-stay-domain-agnostic.md) | Design-system primitives stay domain-agnostic | frontend | policy | policy (not machine-enforced) |
| [ADR-061](061-security-is-enforced-server-side.md) | Security is enforced server-side | backend | policy | policy (not machine-enforced) |
| [ADR-062](062-dependencies-require-justification.md) | Dependencies require justification | process | accepted | `adr-062.sh` |
| [ADR-063](063-production-readiness-is-behavior-based.md) | Production readiness is behavior-based | process | policy | policy (not machine-enforced) |
| [ADR-064](064-keep-react-boring.md) | Keep React boring | frontend | accepted | `adr-064.sh` |
| [ADR-065](065-large-features-live-in-feature-folders.md) | Large features live in feature folders | frontend | policy | policy (not machine-enforced) |
| [ADR-066](066-libraryitem-browse-surfaces-return-structured.md) | `LibraryItem` — browse surfaces return structured, tagged entries | backend | amended | `browse.rs`, `listing_payload_tests.rs` |
| [ADR-067](067-multiprovider-ids-no-waste-multi-source-enrichment.md) | Multiprovider IDs & no-waste multi-source enrichment | backend | amended | `tests.rs`, `schema_tests.rs`, `replacement.rs` |
| [ADR-068](068-artwork-variants-first-class-local-image-cache.md) | Artwork variants + first-class local image cache | backend | amended | `image.rs` |
| [ADR-069](069-playback-serving-three-way-plan-remux-cache-hls.md) | Playback serving — three-way plan, remux cache, HLS session lifecycle, audio passthrough & output codec | backend | accepted | `playback.rs`, `tests.rs` |
| [ADR-070](070-one-compound-browse-query-engine-behind-every.md) | One compound browse-query engine behind every listing | backend | amended | `tests.rs` |
| [ADR-071](071-user-owned-resources-are-private-to-their-owner.md) | User-owned resources are private to their owner | backend | accepted | `share.rs` |
| [ADR-072](072-profiles-own-viewer-persona-and-preferences.md) | Profiles own viewer persona and preferences | backend | amended | `tests.rs` |
| [ADR-073](073-workspace-crate-boundaries.md) | Workspace crate boundaries | backend | amended | `adr-073.sh` |
| [ADR-074](074-data-lifecycle-restrict-by-default.md) | Data lifecycle -- RESTRICT by default, CASCADE exceptions, explicit retention | backend | amended | `adr-074.sh` |
| [ADR-075](075-code-organisation-boundaries-decomposition-grouping.md) | Code organisation — boundaries, decomposition, grouping | process | accepted | `adr-075.sh` |
| [ADR-076](076-onboarding-state-is-account-scoped.md) | Onboarding state is account-scoped and the tour is self-contained | frontend | accepted | `preferences.rs` |
| [ADR-077](077-client-devices-are-browser-installations.md) | Client devices are browser installations, not physical machines | backend | amended | `tests.rs` |
| [ADR-078](078-personas-are-declarative-shell-variants.md) | Personas are declarative shell variants, not forked components | frontend | superseded | `adr-089.sh` |
| [ADR-079](079-one-generic-background-job-scheduler.md) | One generic background-job scheduler | backend | amended | `tests.rs` |
| [ADR-080](080-cross-provider-score-normalization-mariner-score.md) | Cross-provider score normalization and the Mariner score | backend | accepted | `tests.rs` |
| [ADR-081](081-local-fulltext-search-fts5-fuzzy-fallback.md) | Local full-text search — SQLite FTS5 with a fuzzy fallback | backend | accepted | `search.rs` |
| [ADR-082](082-home-feed-ordering-policy.md) | Home feed ordering policy (deterministic cold start, permanent fallback) | backend | accepted | `home.rs` |
| [ADR-083](083-items-without-usable-metadata-are-hidden.md) | Items without usable metadata are hidden from user-facing listings | backend | accepted | `tests.rs` |
| [ADR-084](084-duplicate-detection-and-resolution.md) | Duplicate detection is identity-first; resolutions persist and are undoable | backend | accepted | `admin.rs` |
| [ADR-085](085-guest-share-scopes-and-token-bound-hls.md) | Guest share scopes and token-bound HLS sessions | backend | accepted | `share.rs` |
| [ADR-086](086-share-invite-qr-uses-a-client-side-encoder.md) | The share invite QR uses a client-side encoder | frontend | accepted | `ShareQr.test.tsx` |
| [ADR-088](088-on-demand-jobs-are-a-persisted-queue.md) | On-demand work is a persisted queue; scheduled tasks are recurrence only | backend | accepted | `tests.rs` |
| [ADR-089](089-themes-are-declarative-packages.md) | Themes are declarative colour palettes | frontend | accepted | `adr-089.sh`, `theme-package.test.ts` |
| [ADR-103](103-write-actor-lanes-are-bounded.md) | Write-actor lanes are bounded and producers await | backend | amended | `tests.rs` |
| [ADR-104](104-supply-chain-controls-on-release-artifacts.md) | Supply-chain controls on release artifacts | release | accepted | `adr-104.sh` |
| [ADR-105](105-library-roots-are-read-only-by-default.md) | Library roots are read-only by default | backend | accepted | `adr-105.sh` |
| [ADR-106](106-sse-is-the-viewer-scoped-event-transport.md) | SSE is the viewer-scoped event transport | backend | accepted | `mod.rs`, `serialization.rs`, `events.rs` |
| [ADR-107](107-runtime-config-is-hot-by-default.md) | Runtime config is hot by default | backend | policy | policy (not machine-enforced) |
| [ADR-108](108-fresh-install-metadata-strategy.md) | Fresh-install metadata: per-install keys, opt-in TVmaze, honest no-key state | backend | accepted | `tests.rs`, `tests.rs`, `tvmaze.rs` |
| [ADR-109](109-shipped-migrations-are-immutable.md) | Shipped migrations are immutable; schema changes are appended | backend | accepted | `adr-109.sh` |
| [ADR-110](110-lifetime-plays.md) | Lifetime plays are independent of current playback progress | backend | accepted | `tests.rs`, `playback.rs`, `tests.rs`, `upgrade_fixtures.rs` |
