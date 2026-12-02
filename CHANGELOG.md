# Changelog

All notable changes to Mariner are documented here. The format is
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

The publish workflow (`.github/workflows/publish.yml`) uses the section for a
tag as the GitHub release body, so the heading must read exactly
`## [<version>]` — an optional ` — YYYY-MM-DD` may follow. A tag without a
matching section falls back to GitHub's generated notes instead of failing;
the section is still expected to exist before the tag is cut
(`docs/deployment.md` §"Building a release").

## [Unreleased]

### Added

- Release integrity in CI (ADR-104): CycloneDX SBOMs for the shipped binary
  and every workspace member (`scripts/sbom.sh`), attached to each release; a
  trivy CVE gate on the pushed image digest; cosign **keyless** image
  signatures plus an SBOM attestation; SHA-256 checksums and keyless blob
  signatures for the released files.
- Secret scanning (gitleaks, full history) and SAST (semgrep) jobs in CI,
  observe-only for their first cycle, with the allowlist policy documented in
  `docs/deployment.md` §"Supply-chain gates".

### Changed

- The workspace is on Rust **edition 2024** (ADR-000): `edition = "2024"` in
  `[workspace.package]`, inherited by every crate. The migration also pulls
  the 2024 rustfmt style edition, so the whole tree is reformatted by
  `cargo fmt --all`.

### Fixed

## [0.1.0] — unreleased

First public release. Not tagged yet; this section is filled in from the
`Unreleased` entries when `v0.1.0` is cut.
