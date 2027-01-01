# Mariner engineering documentation

This tree documents the server's internals, tests, performance, security, and
release process. User-facing guides live in
[mariner-docs](https://github.com/mariner-hq/mariner-docs): installation,
configuration, remote access, features, API reference, and roadmap.

## Start here

| Doc | Covers |
|---|---|
| [Architecture](architecture.md) | Crates, schema, ERD, data flows, config resolution, error mapping, repositories |
| [Pagination](pagination.md) | List contracts, query bounds, continuation and web recovery |
| [Testing](testing.md) | Nextest, Miri, criterion, coverage, and what runs on pull requests |
| [Benchmarks](benchmarks.md) | Measured scan, playback, memory, and idle behavior against the targets |
| [Chaos and failure injection](chaos.md) | The `mariner-chaos` scenario matrix and how to run it |
| [Security threat model](security/threat-model.md) | Assets, trust boundaries, adversaries, controls, review triggers |
| [Packaging and releases](packaging.md) | Docker, single binary, SBOM, signing, supply-chain gates, multi-arch, ffmpeg |
| [Device matrix](qa/device-matrix.md) | Server/transcode and client/device playback acceptance matrix, check definitions, sample set |
| [Production validation](qa/production-validation.md) | Pre-upgrade safety, verification checklist, and production-library coverage record |

## API contract

The OpenAPI document at `/api/v1/openapi.json` is compiled from the route
annotations. It is the source of truth for endpoints, request bodies, response
schemas, and status codes. The interactive reference is served at
`/api/v1/docs`.

## Agent skill setup

- [Issue tracker](agents/issue-tracker.md): It's a Plan, project `MAR`
- [Triage labels](agents/triage-labels.md): the five triage state labels
- [Domain docs](agents/domain.md): glossary and ADR consumption rules

## Decisions and local planning

Architecture decisions live in
[`.agents/decisions/`](../.agents/decisions/README.md).

`docs/plans/` is gitignored local scratch. It holds active working plans,
archived plans, competitive research, and internal QA records. Nothing in that
directory is published, and nothing under `docs/` should link to it.

## Keeping this tree useful

- Keep `architecture.md` in sync with schema, scanner, provider, error, config,
  flow, and repository changes.
- Do not append feature history to `architecture.md`. Put user-facing feature
  prose in mariner-docs and code-coupled detail here.
- Benchmark numbers belong in `benchmarks.md`, not in commit messages alone.
- Release process changes belong in `packaging.md`.
