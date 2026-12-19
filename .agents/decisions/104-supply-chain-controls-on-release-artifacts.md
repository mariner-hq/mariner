---
id: 104
title: "Supply-chain controls on release artifacts"
status: accepted
area: release
date: 2026-11-29
enforced_by:
  - scripts/adr/guards/adr-104.sh
---

# ADR-104: Supply-chain controls on release artifacts

## Rule

1. **SBOM per release.** Every published build carries a CycloneDX SBOM of
   the shipped binary's dependency closure, produced by `scripts/sbom.sh`
   with a pinned `cargo-cyclonedx`. SBOMs are release assets, never repo
   content (gitignored), and the workflow attaches them to the release.
2. **The image is scanned before it is signed.** trivy runs against the
   **pushed digest** and fails the publish on CRITICAL/HIGH findings that
   have an upstream fix (`--ignore-unfixed`). Accepted findings live in
   `.trivyignore.yaml`: one vulnerability id, a written statement, and an
   expiry date that re-arms the gate. Widening the severity filter, dropping
   `ignore-unfixed`, or deleting a report to get a green run is forbidden.
3. **Signatures are keyless.** Image digests and release files are signed
   with Sigstore cosign using GitHub OIDC (`id-token: write`), and the SBOM is
   attested to the digest. No long-lived signing key is introduced. Signing
   is gated on the build and the scan, so a green publish always implies a
   signed digest; a signing step must fail loudly, never be skipped.
4. **Everything released is verifiable.** Released files carry a SHA-256
   checksums file, that file itself is signed, and images are referenced by
   digest. The tag release job verifies and signs the aggregate
   `SHA256SUMS.txt` and every single-binary tarball with keyless cosign blob
   signatures. Consumers verify against the workflow identity, not a shared
   key.
5. **Scanners gate by policy, not by deletion.** gitleaks (full history) and
   semgrep run in CI. Allowlists (`.gitleaks.toml`, `.trivyignore.yaml`)
   require a reason and are reviewed like code; a real credential is
   rotated, never allowlisted. A scan may start observe-only, with documented
   exit criteria, but its reports are always kept.
6. **Pin what runs.** New third-party GitHub Actions are pinned to a full
   commit SHA (release tag in a trailing comment); downloaded CLI tools are
   pinned by version, and binaries fetched at run time are checksum-verified.
7. **Multi-arch publishes both natives.** The application image is a
   `linux/amd64` + `linux/arm64` manifest list built on native runners
   (`ubuntu-latest` and `ubuntu-24.04-arm`), not under QEMU. Per-arch digests
   are merged into the tagged index, and each architecture is scanned before
   signing. The runtime stage requires a matching multi-arch
   `mariner-ffmpeg` artifact and asserts the copied ffmpeg ELF architecture
   against `TARGETARCH`.

## Enforcement

- `scripts/adr/guards/adr-104.sh` — checks the wiring (SBOM script, trivy
  gate, cosign, `id-token: write`, secret/SAST jobs, SHA-pinned third-party
  actions, allowlist files), requires both architectures and the native
  arm64 runner in the publish workflow, and checks the Dockerfile's
  `TARGETARCH` ffmpeg-architecture assertion.
- The controls themselves run in `ci.yml` / `publish.yml`; a broken step
  fails the run rather than degrading quietly.

## Consequences

- A publish takes longer (SBOM + scan + sign) and can fail for reasons
  outside the commit, such as a new fixable CVE in the base image. That is
  intended: the failure is visible and the allowlist is the documented
  escape hatch, with a forced re-review date.
- Verification needs no shared secret or key ceremony, at the cost of
  public signature metadata (Rekor is a public transparency log).
- Older workflows keep `@vN` pins for GitHub first-party actions; a
  pinned-SHA sweep plus automated bumping is follow-up work, not a
  regression introduced here.
